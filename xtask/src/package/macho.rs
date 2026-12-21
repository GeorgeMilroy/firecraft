//! The deployment target recorded in a Mach-O program (PRD-062): the oldest macOS each of its
//! architectures says it runs on, read from the program's own bytes, so that `package verify dmg`
//! can refuse a build that the toolchain or a dependency raised above the floor the row names.
//!
//! The linker records the target in a load command of each architecture's header: since macOS
//! 10.14's tools `LC_BUILD_VERSION` (its `minos`), before that `LC_VERSION_MIN_MACOSX` (its
//! `version`). Both encode `X.Y.Z` as `X << 16 | Y << 8 | Z`. A universal program is a fat file:
//! a big-endian header that lists, for each architecture, where its own Mach-O file lies.
//!
//! Only what is needed is read: the fat header, each 64-bit little-endian Mach-O header and its
//! load commands. Anything else (a 32-bit slice, a load command that runs past the end, a slice
//! with no version command) is an error that names it, never a pass.

use std::fmt;

/// The fat header's magic numbers, read big-endian: 32-bit and 64-bit offsets.
const FAT_MAGIC: u32 = 0xcafe_babe;
const FAT_MAGIC_64: u32 = 0xcafe_babf;
/// A 64-bit Mach-O header's magic, read little-endian, as both Apple architectures write it.
const MH_MAGIC_64: u32 = 0xfeed_facf;
/// The size of a 64-bit Mach-O header.
const HEADER_64: usize = 32;
/// The load commands that hold the deployment target.
const LC_VERSION_MIN_MACOSX: u32 = 0x24;
const LC_BUILD_VERSION: u32 = 0x32;
/// `LC_BUILD_VERSION`'s platform number for macOS.
const PLATFORM_MACOS: u32 = 1;
/// How many architectures a fat file may list before it is refused as malformed.
const MAX_ARCHS: u32 = 16;

/// A macOS version as a Mach-O file encodes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32);

impl Version {
    /// `X.Y` or `X.Y.Z`.
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split('.').collect();
        let number = |part: Option<&&str>| -> Option<u32> {
            match part {
                None => Some(0),
                Some(part) if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) => {
                    part.parse().ok()
                }
                Some(_) => None,
            }
        };
        if !(2..=3).contains(&parts.len()) {
            return None;
        }
        let major = u16::try_from(number(parts.first())?).ok()?;
        let minor = u8::try_from(number(parts.get(1))?).ok()?;
        let patch = u8::try_from(number(parts.get(2))?).ok()?;
        let [high, low] = major.to_be_bytes();
        Some(Self(u32::from_be_bytes([high, low, minor, patch])))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [high, low, minor, patch] = self.0.to_be_bytes();
        let major = u16::from_be_bytes([high, low]);
        if patch == 0 {
            write!(f, "{major}.{minor}")
        } else {
            write!(f, "{major}.{minor}.{patch}")
        }
    }
}

/// One architecture of a program and the macOS version it was built for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slice {
    /// `x86_64`, `arm64`, or the CPU type's number.
    pub arch: String,
    pub minimum: Version,
}

/// `base + plus`, or an error when that overflows.
fn offset(base: usize, plus: usize) -> Result<usize, String> {
    base.checked_add(plus)
        .ok_or_else(|| String::from("an offset overflows"))
}

/// The `N` bytes at `at`.
fn bytes_at<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N], String> {
    bytes
        .get(at..offset(at, N)?)
        .and_then(|slice| <[u8; N]>::try_from(slice).ok())
        .ok_or_else(|| format!("the file ends at byte {} inside a header", bytes.len()))
}

fn u32_at(bytes: &[u8], at: usize, big_endian: bool) -> Result<u32, String> {
    let word = bytes_at::<4>(bytes, at)?;
    Ok(if big_endian {
        u32::from_be_bytes(word)
    } else {
        u32::from_le_bytes(word)
    })
}

fn to_usize(value: u64) -> Result<usize, String> {
    usize::try_from(value).map_err(|_| String::from("an offset does not fit this machine"))
}

fn arch_name(cpu_type: u32) -> String {
    match cpu_type {
        0x0100_0007 => String::from("x86_64"),
        0x0100_000c => String::from("arm64"),
        other => format!("cpu type {other:#x}"),
    }
}

/// The deployment target of every architecture of the program `bytes`, thin or universal.
pub fn minimum_versions(bytes: &[u8]) -> Result<Vec<Slice>, String> {
    let magic = u32_at(bytes, 0, true)?;
    if magic != FAT_MAGIC && magic != FAT_MAGIC_64 {
        return Ok(vec![thin_minimum(bytes)?]);
    }
    let wide = magic == FAT_MAGIC_64;
    let count = u32_at(bytes, 4, true)?;
    if count == 0 || count > MAX_ARCHS {
        return Err(format!("the fat header lists {count} architectures"));
    }
    let entry: usize = if wide { 32 } else { 20 };
    let mut slices = Vec::new();
    let mut at = 8_usize;
    for _ in 0..count {
        let cpu_type = u32_at(bytes, at, true)?;
        let (start, size) = if wide {
            (
                u64::from_be_bytes(bytes_at::<8>(bytes, offset(at, 8)?)?),
                u64::from_be_bytes(bytes_at::<8>(bytes, offset(at, 16)?)?),
            )
        } else {
            (
                u64::from(u32_at(bytes, offset(at, 8)?, true)?),
                u64::from(u32_at(bytes, offset(at, 12)?, true)?),
            )
        };
        let start = to_usize(start)?;
        let end = offset(start, to_usize(size)?)?;
        let thin = bytes.get(start..end).ok_or_else(|| {
            format!(
                "the architecture {} lies outside the file",
                arch_name(cpu_type)
            )
        })?;
        slices.push(thin_minimum(thin)?);
        at = offset(at, entry)?;
    }
    Ok(slices)
}

/// The deployment target of one 64-bit Mach-O file.
fn thin_minimum(bytes: &[u8]) -> Result<Slice, String> {
    if u32_at(bytes, 0, false)? != MH_MAGIC_64 {
        return Err(String::from(
            "an architecture is not a 64-bit little-endian Mach-O file",
        ));
    }
    let arch = arch_name(u32_at(bytes, 4, false)?);
    let commands = u32_at(bytes, 16, false)?;
    let mut at = HEADER_64;
    let mut found: Option<Version> = None;
    for _ in 0..commands {
        let command = u32_at(bytes, at, false)?;
        let size = to_usize(u64::from(u32_at(bytes, offset(at, 4)?, false)?))?;
        let end = offset(at, size)?;
        if size < 8 || end > bytes.len() {
            return Err(format!(
                "{arch}: a load command at byte {at} has the size {size}"
            ));
        }
        let version = match command {
            LC_BUILD_VERSION if u32_at(bytes, offset(at, 8)?, false)? == PLATFORM_MACOS => {
                Some(Version(u32_at(bytes, offset(at, 12)?, false)?))
            }
            LC_BUILD_VERSION => {
                return Err(format!(
                    "{arch}: the build version names a platform other than macOS"
                ));
            }
            LC_VERSION_MIN_MACOSX => Some(Version(u32_at(bytes, offset(at, 8)?, false)?)),
            _ => None,
        };
        if let Some(version) = version {
            if found.is_some_and(|earlier| earlier != version) {
                return Err(format!(
                    "{arch}: two load commands record different deployment targets"
                ));
            }
            found = Some(version);
        }
        at = end;
    }
    let minimum = found.ok_or_else(|| {
        format!("{arch}: no load command records a deployment target (LC_BUILD_VERSION)")
    })?;
    Ok(Slice { arch, minimum })
}

/// What is wrong with the program `name`, whose bytes are `bytes`, against the floor `floor`
/// (`X.Y`): an architecture built for a later macOS than the floor, or a program whose target
/// cannot be read. Empty when every architecture starts on the floor.
pub fn floor_problems(name: &str, bytes: &[u8], floor: &str) -> Vec<String> {
    let Some(wanted) = Version::parse(floor) else {
        return vec![format!("the floor `{floor}` is not a macOS version")];
    };
    match minimum_versions(bytes) {
        Err(error) => vec![format!(
            "{name}: the deployment target cannot be read: {error}"
        )],
        Ok(slices) => slices
            .iter()
            .filter(|slice| slice.minimum > wanted)
            .map(|slice| {
                format!(
                    "{name} ({}) needs macOS {}, above the floor of macOS {wanted} (PRD-062)",
                    slice.arch, slice.minimum
                )
            })
            .collect(),
    }
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test code: headers of a few hundred bytes built by hand"
)]
mod tests {
    use super::{Version, floor_problems, minimum_versions};
    use firecraft_testkit::covers;

    const X86_64: u32 = 0x0100_0007;
    const ARM64: u32 = 0x0100_000c;

    fn version(major: u32, minor: u32) -> u32 {
        (major << 16) | (minor << 8)
    }

    /// A 64-bit Mach-O header with `commands`, each `(command, payload)`; the size of each is
    /// written as the header of the command says.
    fn thin(cpu: u32, commands: &[(u32, Vec<u32>)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (command, payload) in commands {
            let size = 8 + 4 * u32::try_from(payload.len()).unwrap_or(0);
            body.extend(command.to_le_bytes());
            body.extend(size.to_le_bytes());
            for word in payload {
                body.extend(word.to_le_bytes());
            }
        }
        let mut bytes = Vec::new();
        for word in [
            0xfeed_facf_u32,
            cpu,
            0,
            2,
            u32::try_from(commands.len()).unwrap_or(0),
            u32::try_from(body.len()).unwrap_or(0),
            0,
            0,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(body);
        bytes
    }

    /// `LC_BUILD_VERSION` for macOS at `minos`, with no tools listed.
    fn build_version(minos: u32) -> (u32, Vec<u32>) {
        (0x32, vec![1, minos, version(15, 0), 0])
    }

    /// A segment command that is no version, to be passed over.
    fn other_command() -> (u32, Vec<u32>) {
        (0x19, vec![0; 16])
    }

    /// A fat file (32-bit offsets) of the thin files, each at a multiple of 64 bytes.
    fn fat(slices: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(0xcafe_babe_u32.to_be_bytes());
        bytes.extend(u32::try_from(slices.len()).unwrap_or(0).to_be_bytes());
        let mut offset = 64_u32;
        let mut placed = Vec::new();
        for (cpu, slice) in slices {
            let size = u32::try_from(slice.len()).unwrap_or(0);
            for word in [*cpu, 0, offset, size, 6] {
                bytes.extend(word.to_be_bytes());
            }
            placed.push((offset, slice));
            offset += size.div_ceil(64) * 64;
        }
        for (at, slice) in placed {
            bytes.resize(usize::try_from(at).unwrap_or(0), 0);
            bytes.extend(slice.iter());
        }
        bytes
    }

    #[test]
    fn the_deployment_target_of_each_architecture_is_read_from_the_program() {
        covers!("PRD-062");
        let arm = thin(ARM64, &[other_command(), build_version(version(11, 0))]);
        let intel = thin(X86_64, &[(0x24, vec![version(10, 12), version(15, 0)])]);
        let slices = minimum_versions(&fat(&[(X86_64, intel.clone()), (ARM64, arm.clone())]));
        let slices = slices.unwrap_or_default();
        let read: Vec<(String, String)> = slices
            .iter()
            .map(|slice| (slice.arch.clone(), slice.minimum.to_string()))
            .collect();
        assert_eq!(
            read,
            [
                (String::from("x86_64"), String::from("10.12")),
                (String::from("arm64"), String::from("11.0")),
            ]
        );
        assert_eq!(
            minimum_versions(&arm).map(|slices| slices.len()),
            Ok(1),
            "a thin program is read as one architecture"
        );
        assert_eq!(Version::parse("11.0"), Some(Version(version(11, 0))));
        assert_eq!(
            Version::parse("10.12.1"),
            Some(Version(version(10, 12) + 1))
        );
        for refused in ["11", "", "11.x", "11.0.0.0", "11..0", "11.300"] {
            assert_eq!(Version::parse(refused), None, "{refused}");
        }
    }

    #[test]
    fn a_program_built_for_a_later_macos_than_the_floor_is_refused() {
        covers!("PRD-062");
        let at = |minos: u32| thin(ARM64, &[build_version(minos)]);
        assert!(floor_problems("FireCraft", &at(version(11, 0)), "11.0").is_empty());
        assert!(floor_problems("FireCraft", &at(version(10, 15)), "11.0").is_empty());
        let problems = floor_problems("FireCraft", &at(version(12, 0)), "11.0");
        assert_eq!(
            problems,
            ["FireCraft (arm64) needs macOS 12.0, above the floor of macOS 11.0 (PRD-062)"]
        );
        let problems = floor_problems("FireCraft", &at(version(11, 0) + 1), "11.0");
        assert_eq!(problems.len(), 1, "11.0.1 is above 11.0: {problems:?}");
        // One architecture above the floor is enough to refuse the universal program.
        let universal = fat(&[
            (X86_64, thin(X86_64, &[build_version(version(11, 0))])),
            (ARM64, thin(ARM64, &[build_version(version(13, 0))])),
        ]);
        let problems = floor_problems("firecraft-cli", &universal, "11.0");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("(arm64) needs macOS 13.0"));
    }

    #[test]
    fn a_program_whose_deployment_target_cannot_be_read_is_refused() {
        covers!("PRD-062");
        let cases: Vec<(&str, Vec<u8>, &str)> = vec![
            ("empty", Vec::new(), "the file ends"),
            (
                "no version",
                thin(ARM64, &[other_command()]),
                "no load command",
            ),
            (
                "truncated",
                thin(ARM64, &[build_version(version(11, 0))])[..40].to_vec(),
                "has the size",
            ),
            (
                "iOS",
                thin(ARM64, &[(0x32, vec![2, version(14, 0), 0, 0])]),
                "other than macOS",
            ),
            (
                "two targets",
                thin(
                    ARM64,
                    &[build_version(version(11, 0)), build_version(version(12, 0))],
                ),
                "different deployment targets",
            ),
            (
                "32-bit",
                0xfeed_face_u32.to_le_bytes().repeat(8),
                "not a 64-bit",
            ),
            (
                "slice outside",
                {
                    let mut bytes = fat(&[(ARM64, thin(ARM64, &[build_version(0)]))]);
                    bytes.truncate(70);
                    bytes
                },
                "lies outside the file",
            ),
        ];
        for (case, bytes, expected) in cases {
            let problems = floor_problems("FireCraft", &bytes, "11.0");
            assert_eq!(problems.len(), 1, "{case}: {problems:?}");
            assert!(problems[0].contains(expected), "{case}: {problems:?}");
        }
        assert_eq!(
            floor_problems("FireCraft", &[], "eleven"),
            ["the floor `eleven` is not a macOS version"]
        );
    }
}
