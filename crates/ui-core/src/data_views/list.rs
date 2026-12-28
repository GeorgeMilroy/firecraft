//! A list that is shared as it grows. What is loaded is held by the state and by the views that
//! draw it at once: a copy costs nothing, and adding to one of them, at the end or in between,
//! copies the few items beside the place, however long the list is.

use std::cell::Cell;
use std::fmt;
use std::sync::Arc;

use crate::tokens::data::{LIST_HALF, LIST_WIDTH};

thread_local! {
    static TOUCHED: Cell<u64> = const { Cell::new(0) };
}

/// Notes that `items` were read or copied: of a list, or of anything else that a frame is not to
/// go through as a whole.
pub fn touch(items: usize) {
    if cfg!(debug_assertions) {
        let items = u64::try_from(items).unwrap_or(u64::MAX);
        TOUCHED.with(|touched| touched.set(touched.get().saturating_add(items)));
    }
}

/// How many items of lists, values of a document and differences between two of its versions were
/// read or copied on this thread. Tests hold the work for what
/// arrives to it; a build without debug assertions does not count.
#[must_use]
pub fn touched() -> u64 {
    TOUCHED.with(Cell::get)
}

/// What an item counts for in [`List::weight`], such as the lines it is drawn on.
pub trait Weigh {
    fn weight(&self) -> usize {
        1
    }
}

impl Weigh for usize {}
impl<T> Weigh for Arc<T> {}

/// How many items a part has, and what they weigh.
#[derive(Clone, Copy, Default)]
struct Sum {
    items: usize,
    weight: usize,
}

impl Sum {
    const fn and(self, other: Self) -> Self {
        Self {
            items: self.items.saturating_add(other.items),
            weight: self.weight.saturating_add(other.weight),
        }
    }
}

#[derive(Clone)]
enum Node<T> {
    Leaf(Vec<T>),
    Branch(Vec<(Sum, Arc<Self>)>),
}

impl<T: Clone + Weigh> Node<T> {
    fn sum(&self) -> Sum {
        match self {
            Self::Leaf(items) => Sum {
                items: items.len(),
                weight: items.iter().map(Weigh::weight).sum(),
            },
            Self::Branch(parts) => parts
                .iter()
                .fold(Sum::default(), |all, (part, _)| all.and(*part)),
        }
    }

    /// The part of a branch that `at` is in, and its place there. The end is in the last.
    fn part_at(parts: &[(Sum, Arc<Self>)], mut at: usize) -> (usize, usize) {
        let last = parts.len().saturating_sub(1);
        for (index, (sum, _)) in parts.iter().enumerate() {
            if at < sum.items || index == last {
                return (index, at);
            }
            at = at.saturating_sub(sum.items);
        }
        (0, at)
    }

    /// Takes the second half away, or, when the list grows at its end, only what is new.
    fn split<I>(all: &mut Vec<I>, at_end: bool) -> Vec<I> {
        let keep = if at_end { LIST_WIDTH } else { LIST_HALF };
        all.split_off(keep.min(all.len()))
    }

    /// Puts `item` at `at`. What does not fit any more is given back, to stand after this.
    fn insert(this: &mut Arc<Self>, at: usize, item: T) -> Option<Arc<Self>> {
        touch(1);
        match copied(this) {
            Self::Leaf(items) => {
                let at = at.min(items.len());
                let at_end = at == items.len();
                items.insert(at, item);
                (items.len() > LIST_WIDTH).then(|| Arc::new(Self::Leaf(Self::split(items, at_end))))
            }
            Self::Branch(parts) => {
                let (index, at) = Self::part_at(parts, at);
                let (sum, part) = parts.get_mut(index)?;
                let more = Self::insert(part, at, item);
                *sum = part.sum();
                let next = index.saturating_add(1);
                let at_end = next == parts.len();
                parts.insert(next.min(parts.len()), more.map(|more| (more.sum(), more))?);
                (parts.len() > LIST_WIDTH)
                    .then(|| Arc::new(Self::Branch(Self::split(parts, at_end))))
            }
        }
    }

    fn remove(this: &mut Arc<Self>, at: usize) -> Option<T> {
        touch(1);
        match copied(this) {
            Self::Leaf(items) => (at < items.len()).then(|| items.remove(at)),
            Self::Branch(parts) => {
                let (index, at) = Self::part_at(parts, at);
                let (sum, part) = parts.get_mut(index)?;
                let gone = Self::remove(part, at)?;
                *sum = part.sum();
                if sum.items == 0 {
                    parts.remove(index);
                }
                Some(gone)
            }
        }
    }
}

/// `node`, to be changed: a copy when others hold it too.
fn copied<T: Clone>(node: &mut Arc<Node<T>>) -> &mut Node<T> {
    if Arc::get_mut(node).is_none()
        && let Node::Leaf(items) = &**node
    {
        touch(items.len());
    }
    Arc::make_mut(node)
}

/// See the module documentation.
#[derive(Clone)]
pub struct List<T> {
    root: Arc<Node<T>>,
    sum: Sum,
}

impl<T> Default for List<T> {
    fn default() -> Self {
        Self {
            root: Arc::new(Node::Leaf(Vec::new())),
            sum: Sum::default(),
        }
    }
}

impl<T: Clone + Weigh + PartialEq> PartialEq for List<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.root, &other.root)
            || (self.len() == other.len() && self.iter().eq(other.iter()))
    }
}

impl<T: Clone + Weigh + Eq> Eq for List<T> {}

/// How many items there are: they may be the project's data (SEC-091).
impl<T> fmt::Debug for List<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple(crate::wire!("list"))
            .field(&self.sum.items)
            .finish()
    }
}

impl<T> List<T> {
    #[must_use]
    pub const fn len(&self) -> usize {
        self.sum.items
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.sum.items == 0
    }

    /// What all items weigh.
    #[must_use]
    pub const fn weight(&self) -> usize {
        self.sum.weight
    }
}

impl<T: Clone + Weigh> List<T> {
    /// The items beside each other that `at` is among, and its place there.
    fn leaf(&self, mut at: usize) -> Option<(&[T], usize)> {
        if at >= self.len() {
            return None;
        }
        let mut node = &*self.root;
        loop {
            match node {
                Node::Leaf(items) => return Some((items, at)),
                Node::Branch(parts) => {
                    let (index, within) = Node::part_at(parts, at);
                    node = &parts.get(index)?.1;
                    at = within;
                }
            }
        }
    }

    #[must_use]
    pub fn get(&self, at: usize) -> Option<&T> {
        touch(1);
        let (items, at) = self.leaf(at)?;
        items.get(at)
    }

    /// The items from `at` on.
    #[must_use]
    pub const fn iter_from(&self, at: usize) -> Iter<'_, T> {
        Iter {
            list: self,
            at,
            beside: &[],
        }
    }

    #[must_use]
    pub const fn iter(&self) -> Iter<'_, T> {
        self.iter_from(0)
    }

    pub fn push(&mut self, item: T) {
        self.insert(self.len(), item);
    }

    /// Puts `item` before the one at `at`, or at the end.
    pub fn insert(&mut self, at: usize, item: T) {
        if let Some(more) = Node::insert(&mut self.root, at, item) {
            let first = (self.root.sum(), self.root.clone());
            self.root = Arc::new(Node::Branch(vec![first, (more.sum(), more)]));
        }
        self.sum = self.root.sum();
    }

    pub fn remove(&mut self, at: usize) -> Option<T> {
        if at >= self.len() {
            return None;
        }
        let gone = Node::remove(&mut self.root, at);
        self.sum = self.root.sum();
        if self.is_empty() {
            *self = Self::default();
        }
        gone
    }

    pub fn replace(&mut self, at: usize, item: T) -> Option<T> {
        let gone = self.remove(at)?;
        self.insert(at, item);
        Some(gone)
    }

    /// Takes the items from the end until `len` are left.
    pub fn truncate(&mut self, len: usize) {
        while self.len() > len {
            self.remove(self.len().saturating_sub(1));
        }
    }

    /// How many items from the start `goes_on` holds for, where it holds for none after them.
    pub fn partition_point(&self, mut goes_on: impl FnMut(&T) -> bool) -> usize {
        let (mut from, mut to) = (0, self.len());
        while from < to {
            let middle = from.midpoint(to);
            if self.get(middle).is_some_and(&mut goes_on) {
                from = middle.saturating_add(1);
            } else {
                to = middle;
            }
        }
        from
    }

    /// The item that the `weight`th unit of weight is of, and what those before it weigh.
    #[must_use]
    pub fn at_weight(&self, weight: usize) -> Option<(usize, usize)> {
        if weight >= self.weight() {
            return None;
        }
        touch(1);
        let mut before = Sum::default();
        let mut node = &*self.root;
        loop {
            match node {
                Node::Leaf(items) => {
                    for item in items {
                        let next = before.weight.saturating_add(item.weight());
                        if weight < next {
                            return Some((before.items, before.weight));
                        }
                        before.weight = next;
                        before.items = before.items.saturating_add(1);
                    }
                    return None;
                }
                Node::Branch(parts) => {
                    let mut inner = None;
                    for (sum, part) in parts {
                        let next = before.and(*sum);
                        if weight < next.weight {
                            inner = Some(part);
                            break;
                        }
                        before = next;
                    }
                    node = inner?;
                }
            }
        }
    }

    /// What the items before `at` weigh.
    #[must_use]
    pub fn weight_before(&self, mut at: usize) -> usize {
        if at >= self.len() {
            return self.weight();
        }
        touch(1);
        let mut before = 0_usize;
        let mut node = &*self.root;
        loop {
            match node {
                Node::Leaf(items) => {
                    let within = items.iter().take(at).map(Weigh::weight).sum();
                    return before.saturating_add(within);
                }
                Node::Branch(parts) => {
                    let (index, within) = Node::part_at(parts, at);
                    for (sum, _) in parts.iter().take(index) {
                        before = before.saturating_add(sum.weight);
                    }
                    let Some((_, part)) = parts.get(index) else {
                        return before;
                    };
                    node = part;
                    at = within;
                }
            }
        }
    }
}

impl List<usize> {
    /// Whether `item` is in this list, whose items rise.
    #[must_use]
    pub fn contains(&self, item: &usize) -> bool {
        self.get(self.partition_point(|it| it < item)) == Some(item)
    }
}

impl<T: Clone + Weigh> FromIterator<T> for List<T> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        let mut list = Self::default();
        for item in items {
            list.push(item);
        }
        list
    }
}

/// The items of a [`List`] in their order.
#[derive(Clone)]
pub struct Iter<'a, T> {
    list: &'a List<T>,
    at: usize,
    /// Those that come next and are beside each other.
    beside: &'a [T],
}

impl<'a, T: Clone + Weigh> Iterator for Iter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<&'a T> {
        if self.beside.is_empty() {
            let (items, at) = self.list.leaf(self.at)?;
            self.beside = items.get(at..)?;
        }
        touch(1);
        let (first, rest) = self.beside.split_first()?;
        self.beside = rest;
        self.at = self.at.saturating_add(1);
        Some(first)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.list.len().saturating_sub(self.at);
        (left, Some(left))
    }
}

impl<T: Clone + Weigh> ExactSizeIterator for Iter<'_, T> {}

impl<'a, T: Clone + Weigh> IntoIterator for &'a List<T> {
    type Item = &'a T;
    type IntoIter = Iter<'a, T>;

    fn into_iter(self) -> Iter<'a, T> {
        self.iter()
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
mod tests {
    use firecraft_testkit::covers;

    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Block(usize);

    impl Weigh for Block {
        fn weight(&self) -> usize {
            self.0 % 5
        }
    }

    /// Numbers that look drawn by lot, the same in every run.
    fn drawn(state: &mut usize, below: usize) -> usize {
        *state = (*state * 25_173 + 13_849) % 65_536;
        *state % below.max(1)
    }

    fn is_as(list: &List<Block>, plain: &[Block]) {
        assert_eq!(list.len(), plain.len());
        assert!(list.iter().eq(plain));
        let half = plain.len() / 2;
        assert!(list.iter_from(half).eq(&plain[half..]));
        let mut before = 0;
        for (at, block) in plain.iter().enumerate() {
            assert_eq!(list.get(at), Some(block));
            assert_eq!(list.weight_before(at), before);
            for unit in before..before + block.weight() {
                assert_eq!(list.at_weight(unit), Some((at, before)));
            }
            before += block.weight();
        }
        assert_eq!(list.weight(), before);
        assert_eq!(
            (list.get(plain.len()), list.at_weight(before)),
            (None, None)
        );
    }

    #[test]
    fn it_holds_what_a_plain_list_holds_through_every_change() {
        covers!("FS-009");
        let (mut list, mut plain) = (List::default(), Vec::new());
        let state = &mut 7;
        for round in 0..6_000_usize {
            // It grows for a while, and shrinks until nothing is left.
            let grows = drawn(state, 10) < if round < 3_000 { 9 } else { 1 };
            let at = drawn(state, plain.len() + 1);
            if grows {
                list.insert(at, Block(round));
                plain.insert(at, Block(round));
            } else if at < plain.len() {
                assert_eq!(list.remove(at), Some(plain.remove(at)));
            } else {
                assert_eq!(list.remove(at), None);
            }
            if round % 500 == 0 {
                is_as(&list, &plain);
            }
        }
        list.truncate(0);
        is_as(&list, &[]);
        list.push(Block(3));
        is_as(&list, &[Block(3)]);
    }

    #[test]
    fn a_copy_stays_as_it_was_while_the_list_goes_on() {
        covers!("FS-009");
        let mut list: List<usize> = (0..10_000).collect();
        let copy = list.clone();
        list.push(10_000);
        list.insert(5_000, 1);
        list.replace(0, 7);
        list.truncate(9_000);
        assert!(copy.iter().copied().eq(0..10_000));
        assert_eq!(
            (list.len(), list.get(0), list.get(5_000)),
            (9_000, Some(&7), Some(&1))
        );
        assert!(copy.contains(&4_321) && !copy.contains(&10_000));
    }

    #[test]
    fn adding_to_a_list_that_others_hold_costs_the_same_however_long_it_is() {
        covers!("FS-009");
        let cost = |len: usize| {
            let mut list: List<usize> = (0..len).collect();
            let before = touched();
            let mut held = Vec::new();
            for item in 0..64 {
                held.push(list.clone());
                list.push(item);
                list.insert(len / 2, item);
            }
            touched() - before
        };
        let (short, long) = (cost(1_000), cost(100_000));
        if cfg!(debug_assertions) {
            assert!(long < short * 2);
        }
    }
}
