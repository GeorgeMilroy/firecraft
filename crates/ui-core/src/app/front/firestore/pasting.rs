//! Text that is pasted into the cells of the table (UX-206): which cells of which documents it
//! falls on, and what each document becomes by it, before anything is sent. The dialog that shows
//! it is that of a change of several documents ([`super::many`]).

use std::rc::Rc;

use firecraft_engine::LeadsTo;
use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, FieldPath, Kind, Map};

use super::many::Step;
use super::spot::Spot;
use crate::data_views::paste::{
    BlockSize, PasteTarget, Unparsed, check_fit, judge_cells, split_bounded,
};
use crate::wire;

/// A text and the field that it falls on.
type Cell = (String, FieldPath);

/// Where a paste goes, as it was when the user asked for it. It goes nowhere else: where another
/// place is shown by then, nothing is pasted.
#[derive(Clone, PartialEq, Eq)]
pub struct PastedAt {
    /// The collection whose table it begins in, with its connection and its database.
    pub collection: Spot,
    /// Where that connection leads.
    pub leads: LeadsTo,
}

/// Why nothing is pasted where another place is shown by now.
#[must_use]
pub fn elsewhere() -> String {
    tr!("Another place is shown or in use there now, so nothing was pasted.")
}

/// The cells of a table from the one where a paste begins, as the user sees them.
pub struct Below {
    pub at: PastedAt,
    /// The documents from its row on, as many as a paste can fall on, and whether each is there.
    pub documents: Vec<(Spot, bool)>,
    /// How many rows are loaded from there on.
    pub rows: usize,
    /// The columns from its own on; none for one that takes no value.
    pub columns: Vec<Option<FieldPath>>,
}

/// What is pasted, laid out over the documents from the cell where it begins.
#[derive(Clone, PartialEq, Eq)]
pub struct Pasted {
    pub(super) at: PastedAt,
    pub(super) spots: Vec<Spot>,
    /// The cells of each of the documents.
    cells: Rc<Vec<Vec<Cell>>>,
    /// How many texts fall on columns that take no value: the ID and what is known about a
    /// document besides its fields.
    pub left_out: usize,
}

/// Counts only: the texts are the user's and the fields the project's (SEC-091).
impl std::fmt::Debug for Pasted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("pasted"))
            .field(wire!("documents"), &self.spots.len())
            .field(wire!("left_out"), &self.left_out)
            .finish_non_exhaustive()
    }
}

impl Pasted {
    /// Lays `text` out over the cells `below`.
    ///
    /// # Errors
    ///
    /// Why nothing is pasted.
    pub fn over(below: &Below, text: &str) -> Result<Self, String> {
        if text.is_empty() {
            return Err(tr!("The clipboard holds no text. Nothing was pasted."));
        }
        let lines = split_bounded(text).map_err(|error| error.said())?;
        let room = BlockSize {
            rows: below.rows,
            columns: below.columns.len(),
        };
        check_fit(&lines, room).map_err(|error| error.said())?;
        let mut pasted = Self {
            at: below.at.clone(),
            spots: Vec::new(),
            cells: Rc::default(),
            left_out: 0,
        };
        let mut cells = Vec::with_capacity(lines.len());
        let mut gone = 0_usize;
        for (line, (spot, there)) in lines.into_iter().zip(&below.documents) {
            let mut of_row = Vec::with_capacity(line.len());
            for (text, column) in line.into_iter().zip(&below.columns) {
                match column {
                    Some(path) => of_row.push((text, path.clone())),
                    None => pasted.left_out = pasted.left_out.saturating_add(1),
                }
            }
            if of_row.is_empty() {
                continue;
            }
            if !there {
                gone = gone.saturating_add(1);
            }
            pasted.spots.push(spot.clone());
            cells.push(of_row);
        }
        if gone > 0 {
            return Err(tr!(
                one: "{count} of the rows it falls on holds no document. Nothing was pasted.",
                other: "{count} of the rows it falls on hold no document. Nothing was pasted.",
                count = gone
            ));
        }
        if cells.is_empty() {
            return Err(tr!(
                "It falls on columns that take no value alone. Nothing was pasted."
            ));
        }
        pasted.cells = Rc::new(cells);
        Ok(pasted)
    }

    /// What becomes of the document at the place `at` among them, whose path is `path` and which
    /// holds `fields`. A field that is not there gets a value of the type `absent`.
    pub(super) fn judge(
        &self,
        (at, path): (usize, &str),
        fields: &Map,
        absent: Option<Kind>,
        this: &DatabaseName,
    ) -> Cells {
        let mut judged = Cells::default();
        let mut cells = Vec::new();
        for (text, column) in self.cells.get(at).into_iter().flatten() {
            let target = PasteTarget::at(at, path, column, fields);
            if target.before.is_none() && text.is_empty() {
                judged.empty = judged.empty.saturating_add(1);
                continue;
            }
            let needs_type = target.needs_type(text);
            judged.needs_type |= needs_type;
            // It is not judged as a type that nobody chose.
            if !needs_type || absent.is_some() {
                cells.push((text.clone(), target));
            }
        }
        let (parsed, refused) = judge_cells(cells, absent.unwrap_or(Kind::String), this);
        judged.refused = refused;
        // A value that is the same already is not written again.
        let other = parsed
            .into_iter()
            .filter(|cell| cell.target.before.as_ref() != Some(&cell.after));
        judged.steps = other
            .map(|cell| Step::Add {
                field: cell.target.column,
                overwrite: cell.target.before.is_some(),
                value: cell.after,
            })
            .collect();
        let mut fields: Vec<&[String]> = judged.steps.iter().map(Step::written).collect();
        fields.sort_unstable();
        // A path sorts directly before the first of those below it.
        let mut pairs = fields.iter().zip(fields.iter().skip(1));
        judged.overlaps = pairs.any(|(above, below)| below.starts_with(above));
        judged
    }
}

/// What the cells of one document come to.
#[derive(Default)]
pub(super) struct Cells {
    pub steps: Vec<Step>,
    pub refused: Vec<Unparsed>,
    /// Empty texts over fields that are not there, which write nothing.
    pub empty: usize,
    /// A value falls on a field that is not there.
    pub needs_type: bool,
    /// A map and something inside of it would both be written.
    pub overlaps: bool,
}
