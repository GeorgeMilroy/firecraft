//! The DLLs a Windows program imports, read from its file (REL-011).
//!
//! A program built for `x86_64-pc-windows-msvc` links the C runtime dynamically unless it is
//! built with `+crt-static`, and then imports `VCRUNTIME140.dll` and the `api-ms-win-crt-*`
//! sets of the Universal C Runtime. A PC without the Visual C++ Redistributable cannot start it,
//! and a runner, which has the redistributable installed, never shows that. So every shipped
//! program is read here: each DLL it imports, at load time or delay-loaded (which fails in the
//! same way, only later), must be one that every supported Windows has ([`SYSTEM_DLLS`]).
//!
//! The reader follows the PE format: the DOS header names where the PE signature is; the COFF
//! header that follows counts the sections and gives the size of the optional header, which must
//! be PE32+ (the 64-bit form; any other is refused); its data directories 1 (imports) and 13
//! (delay-load imports) give the relative virtual addresses of the import tables, which the
//! section headers map to offsets in the file; each table is a list of descriptors ended by an
//! empty one, each naming its DLL. Every read is checked against the file's length, every count
//! is limited, and a name must be printable ASCII, so that a damaged or hostile file yields an
//! error, never a wrong answer or a panic.

/// The DLLs the shipped programs may import, compared without regard to case: exactly those the
/// desktop app and the CLI import when built with `+crt-static`. The oldest supported Windows is
/// Windows 10 22H2 (spec 001, section 7); each of these is part of Windows itself, from Windows 8
/// or earlier, and of no redistributable:
///
/// - `kernel32.dll` and `ntdll.dll`: the base of the Win32 API and the native API under it;
/// - `advapi32.dll`: the security part of the Win32 API, from which the keychain adapter takes
///   the Credential Manager (`CredReadW`, `CredWriteW`, `CredDeleteW`, `CredFree`), where the
///   key of the local store is kept (LOC-017);
/// - `bcryptprimitives.dll`: the cryptographic primitives of Windows, from which Rust's standard
///   library takes random numbers (`ProcessPrng`);
/// - `api-ms-win-core-synch-l1-2-0.dll`: the API set through which Rust's standard library calls
///   `WaitOnAddress`; an API set is no file to ship, the loader of Windows resolves it;
/// - `api-ms-win-core-winrt-l1-1-0.dll`: the API set of the Windows Runtime (`RoInitialize`,
///   `RoGetActivationFactory`), through which the desktop app reads whether Windows shows
///   animations (`UISettings`); the Windows Runtime is part of Windows from Windows 8;
/// - `user32.dll`, `gdi32.dll`, `imm32.dll` (input methods), `shell32.dll`, `uxtheme.dll`
///   (visual styles) and `dwmapi.dll` (the desktop window manager): windows and input, used by
///   winit;
/// - `ole32.dll`, `oleaut32.dll` and `combase.dll`: COM, used by the clipboard and by drag and
///   drop;
/// - `uiautomationcore.dll`: UI Automation, through which AccessKit gives screen readers the
///   interface;
/// - `opengl32.dll`, `dxgi.dll` and `setupapi.dll`: the OpenGL loader, DirectX Graphics
///   Infrastructure and the device setup API, through which wgpu finds and drives the graphics
///   adapter (Direct3D 12 itself is loaded at run time, and so not imported);
/// - `ws2_32.dll`: Windows Sockets 2, part of Windows since Windows NT 4.0, through which the
///   HTTP adapter's networking (tokio and socket2, under reqwest) opens, uses and closes TCP
///   connections and looks names up (`WSAStartup`, `WSASocketW`, `WSAIoctl`, `WSASend`,
///   `WSAGetLastError`, `connect`, `bind`, `send`, `recv`, `shutdown`, `closesocket`,
///   `getaddrinfo`, `freeaddrinfo`, `getsockname`, `getpeername`, `getsockopt`, `setsockopt`,
///   `ioctlsocket`);
/// - `crypt32.dll`: the CryptoAPI of Windows, part of Windows since Windows 2000, through which
///   the platform verifier of the HTTP adapter checks a server's certificate chain against the
///   trust store of Windows (`CertOpenStore`, `CertCloseStore`, `CertAddEncodedCertificateToStore`,
///   `CertSetCertificateContextProperty`, `CertCreateCertificateChainEngine`,
///   `CertFreeCertificateChainEngine`, `CertGetCertificateChain`, `CertFreeCertificateChain`,
///   `CertVerifyCertificateChainPolicy`, `CertFreeCertificateContext`).
///
/// A DLL a new dependency brings in is added here only with the reason it is part of Windows.
pub const SYSTEM_DLLS: &[&str] = &[
    "advapi32.dll",
    "api-ms-win-core-synch-l1-2-0.dll",
    "api-ms-win-core-winrt-l1-1-0.dll",
    "bcryptprimitives.dll",
    "combase.dll",
    "crypt32.dll",
    "dwmapi.dll",
    "dxgi.dll",
    "gdi32.dll",
    "imm32.dll",
    "kernel32.dll",
    "ntdll.dll",
    "ole32.dll",
    "oleaut32.dll",
    "opengl32.dll",
    "setupapi.dll",
    "shell32.dll",
    "uiautomationcore.dll",
    "user32.dll",
    "uxtheme.dll",
    "ws2_32.dll",
];

/// The beginnings of the names of the DLLs of the C and C++ runtime linked dynamically: those of
/// Visual C++ (`vcruntime`, `msvcp`, `concrt`, `vccorlib`), which a PC has only with the Visual
/// C++ Redistributable, and those of the Universal C Runtime (`ucrtbase`, `api-ms-win-crt-`). A
/// program built with `+crt-static` imports none of them, so one that does was built without it,
/// and is refused by name with what to do.
const RUNTIME_PREFIXES: &[&str] = &[
    "vcruntime",
    "msvcp",
    "api-ms-win-crt-",
    "ucrtbase",
    "concrt",
    "vccorlib",
];

/// The most descriptors one import table may hold, and the most sections: far more than any real
/// program has, and few enough that a damaged count ends quickly.
const MAX_DESCRIPTORS: usize = 4096;
const MAX_SECTIONS: usize = 96;
/// The longest DLL name read.
const MAX_NAME: usize = 260;

/// The magic number of a PE32+ optional header, and of a PE32 one.
const PE32_PLUS: u16 = 0x20b;
const PE32: u16 = 0x10b;
/// The indexes of the import and the delay-load import directories.
const IMPORT_DIRECTORY: usize = 1;
const DELAY_IMPORT_DIRECTORY: usize = 13;
/// The sizes of an import descriptor and of a delay-load descriptor.
const IMPORT_DESCRIPTOR: usize = 20;
const DELAY_DESCRIPTOR: usize = 32;

/// The DLLs a program imports.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Imports {
    /// Loaded with the program.
    pub load: Vec<String>,
    /// Loaded when first called.
    pub delayed: Vec<String>,
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, String> {
    bytes
        .get(at..at.saturating_add(2))
        .and_then(|slice| slice.try_into().ok())
        .map(u16::from_le_bytes)
        .ok_or_else(|| format!("the file ends at {at:#x}, inside a header"))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    bytes
        .get(at..at.saturating_add(4))
        .and_then(|slice| slice.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| format!("the file ends at {at:#x}, inside a header"))
}

fn offset(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

/// A section: where it is in memory and in the file.
#[derive(Debug, Clone, Copy)]
struct Section {
    address: u32,
    virtual_size: u32,
    raw_size: u32,
    raw_offset: u32,
}

/// The headers the import tables are found with.
struct Image {
    sections: Vec<Section>,
    /// Each data directory: its relative virtual address and size.
    directories: Vec<(u32, u32)>,
}

impl Image {
    fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.get(..2) != Some(b"MZ") {
            return Err(String::from("it has no DOS header (`MZ`)"));
        }
        let pe = offset(u32_at(bytes, 0x3c)?);
        if bytes.get(pe..pe.saturating_add(4)) != Some(b"PE\0\0") {
            return Err(format!("it has no PE signature at {pe:#x}"));
        }
        let coff = pe.saturating_add(4);
        let section_count = usize::from(u16_at(bytes, coff.saturating_add(2))?);
        let optional_size = usize::from(u16_at(bytes, coff.saturating_add(16))?);
        let optional = coff.saturating_add(20);
        match u16_at(bytes, optional)? {
            PE32_PLUS => {}
            PE32 => {
                return Err(String::from(
                    "it is a 32-bit program (PE32), and only 64-bit ones (PE32+) are read",
                ));
            }
            other => {
                return Err(format!(
                    "its optional header has the unknown magic number {other:#x}"
                ));
            }
        }
        if optional_size < 112 {
            return Err(format!(
                "its optional header is {optional_size} bytes, too short for PE32+"
            ));
        }
        let declared = offset(u32_at(bytes, optional.saturating_add(108))?);
        let fit = optional_size.saturating_sub(112) / 8;
        let count = declared.min(fit).min(16);
        let mut directories = Vec::with_capacity(count);
        for index in 0..count {
            let at = optional
                .saturating_add(112)
                .saturating_add(index.saturating_mul(8));
            directories.push((u32_at(bytes, at)?, u32_at(bytes, at.saturating_add(4))?));
        }
        if section_count > MAX_SECTIONS {
            return Err(format!(
                "it declares {section_count} sections, more than {MAX_SECTIONS}"
            ));
        }
        let table = optional.saturating_add(optional_size);
        let mut sections = Vec::with_capacity(section_count);
        for index in 0..section_count {
            let at = table.saturating_add(index.saturating_mul(40));
            sections.push(Section {
                virtual_size: u32_at(bytes, at.saturating_add(8))?,
                address: u32_at(bytes, at.saturating_add(12))?,
                raw_size: u32_at(bytes, at.saturating_add(16))?,
                raw_offset: u32_at(bytes, at.saturating_add(20))?,
            });
        }
        Ok(Self {
            sections,
            directories,
        })
    }

    /// The offset in the file of the relative virtual address `rva`: inside a section's data as
    /// the file holds it, or an error.
    fn file_offset(&self, rva: u32) -> Result<usize, String> {
        self.sections
            .iter()
            .find_map(|section| {
                let into = rva.checked_sub(section.address)?;
                let extent = section.virtual_size.max(section.raw_size);
                (into < extent && into < section.raw_size)
                    .then(|| offset(section.raw_offset).saturating_add(offset(into)))
            })
            .ok_or_else(|| format!("the address {rva:#x} is in no section of the file"))
    }

    fn directory(&self, index: usize) -> Option<(u32, u32)> {
        self.directories
            .get(index)
            .copied()
            .filter(|(rva, _)| *rva != 0)
    }
}

/// The NUL-terminated ASCII name at `at`.
fn name_at(bytes: &[u8], at: usize) -> Result<String, String> {
    let tail = bytes
        .get(at..)
        .ok_or_else(|| format!("a DLL name at {at:#x} is past the end of the file"))?;
    let end = tail
        .iter()
        .take(MAX_NAME)
        .position(|byte| *byte == 0)
        .ok_or_else(|| format!("the DLL name at {at:#x} is not ended within {MAX_NAME} bytes"))?;
    let name = tail.get(..end).unwrap_or_default();
    if name.is_empty() || !name.iter().all(|byte| byte.is_ascii_graphic()) {
        return Err(format!("the DLL name at {at:#x} is not printable ASCII"));
    }
    Ok(String::from_utf8_lossy(name).into_owned())
}

/// Reads the address of the DLL name of the descriptor at an offset of the file.
type NameOf = dyn Fn(&[u8], usize) -> Result<u32, String>;

/// The DLLs named by the descriptors at `start`, each `size` bytes, until an empty one; `name_of`
/// reads the address of a descriptor's name.
fn table(
    bytes: &[u8],
    image: &Image,
    start: usize,
    size: usize,
    name_of: &NameOf,
) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for index in 0..MAX_DESCRIPTORS {
        let at = start.saturating_add(index.saturating_mul(size));
        let descriptor = bytes
            .get(at..at.saturating_add(size))
            .ok_or_else(|| String::from("an import table runs past the end of the file"))?;
        if descriptor.iter().all(|byte| *byte == 0) {
            return Ok(names);
        }
        let rva = name_of(bytes, at)?;
        names.push(name_at(bytes, image.file_offset(rva)?)?);
    }
    Err(format!(
        "an import table has no end within {MAX_DESCRIPTORS} entries"
    ))
}

/// The DLLs the program `bytes` imports, in the order of its tables.
pub fn imports(bytes: &[u8]) -> Result<Imports, String> {
    let image = Image::read(bytes)?;
    let mut found = Imports::default();
    if let Some((rva, _)) = image.directory(IMPORT_DIRECTORY) {
        let start = image.file_offset(rva)?;
        found.load = table(bytes, &image, start, IMPORT_DESCRIPTOR, &|bytes, at| {
            let name = u32_at(bytes, at.saturating_add(12))?;
            if name == 0 {
                Err(String::from("an import descriptor names no DLL"))
            } else {
                Ok(name)
            }
        })?;
    }
    if let Some((rva, _)) = image.directory(DELAY_IMPORT_DIRECTORY) {
        let start = image.file_offset(rva)?;
        found.delayed = table(bytes, &image, start, DELAY_DESCRIPTOR, &|bytes, at| {
            let attributes = u32_at(bytes, at)?;
            let name = u32_at(bytes, at.saturating_add(4))?;
            if name == 0 {
                return Err(String::from("a delay-load descriptor names no DLL"));
            }
            // Bit 0 says that the name is given by its relative virtual address. Without it, the
            // field holds a virtual address, the form of old 32-bit linkers; such a file is
            // refused rather than guessed at.
            if attributes & 1 == 0 {
                return Err(String::from(
                    "a delay-load descriptor gives its DLL name by virtual address, which is not \
                     read",
                ));
            }
            Ok(name)
        })?;
    }
    Ok(found)
}

/// What is wrong with the DLLs `imports`: one of the C or C++ runtime, or one outside
/// [`SYSTEM_DLLS`].
pub fn problems(imports: &Imports) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, how) in imports
        .load
        .iter()
        .map(|name| (name, "imports"))
        .chain(imports.delayed.iter().map(|name| (name, "delay-loads")))
    {
        let lower = name.to_ascii_lowercase();
        if RUNTIME_PREFIXES
            .iter()
            .any(|prefix| lower.starts_with(prefix))
        {
            problems.push(format!(
                "it {how} {name}, a DLL of the C runtime linked dynamically, which comes with the \
                 Visual C++ Redistributable that a PC may lack; build it with \
                 `-C target-feature=+crt-static`, as `cargo xtask package windows` does"
            ));
        } else if !SYSTEM_DLLS.contains(&lower.as_str()) {
            problems.push(format!(
                "it {how} {name}, which is not on the list of DLLs every supported Windows has \
                 (xtask/src/pe.rs); add it there only if Windows itself provides it"
            ));
        }
    }
    problems
}

/// Reads the imports of the program `name` and fails unless every DLL is one Windows has;
/// prints them when it passes.
pub fn check_program(name: &str, bytes: &[u8]) -> Result<(), String> {
    let imports =
        imports(bytes).map_err(|error| format!("{name}: cannot read imports: {error}"))?;
    let problems = problems(&imports);
    if !problems.is_empty() {
        return Err(format!(
            "{name} will not start on every supported Windows (REL-011):\n  {}",
            problems.join("\n  ")
        ));
    }
    println!(
        "{name} imports only DLLs of Windows: {}",
        imports.load.join(", ")
    );
    if !imports.delayed.is_empty() {
        println!("{name} delay-loads: {}", imports.delayed.join(", "));
    }
    Ok(())
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test code: offsets into a program of a few hundred kilobytes built by hand"
)]
mod tests {
    use super::{Imports, imports, problems};
    use firecraft_testkit::covers;

    /// Where the parts of [`program`] sit: one section `.rdata` at relative virtual address
    /// 0x1000, held in the file from 0x200.
    const SECTION_RVA: u32 = 0x1000;
    const SECTION_FILE: usize = 0x200;
    const SECTION_SIZE: usize = 0x200;

    fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
        bytes[at..at + value.len()].copy_from_slice(value);
    }

    /// A minimal PE32+ program importing `load` and delay-loading `delayed`, by hand.
    fn program(load: &[&str], delayed: &[&str]) -> Vec<u8> {
        let mut bytes = vec![0_u8; SECTION_FILE + SECTION_SIZE];
        put(&mut bytes, 0, b"MZ");
        let pe = 0x80_usize;
        put(&mut bytes, 0x3c, &(pe as u32).to_le_bytes());
        put(&mut bytes, pe, b"PE\0\0");
        let coff = pe + 4;
        put(&mut bytes, coff, &0x8664_u16.to_le_bytes());
        put(&mut bytes, coff + 2, &1_u16.to_le_bytes());
        let optional_size = 112 + 16 * 8;
        put(&mut bytes, coff + 16, &(optional_size as u16).to_le_bytes());
        let optional = coff + 20;
        put(&mut bytes, optional, &0x20b_u16.to_le_bytes());
        put(&mut bytes, optional + 24, &0x1_4000_0000_u64.to_le_bytes());
        put(&mut bytes, optional + 108, &16_u32.to_le_bytes());
        let section = optional + optional_size;
        put(&mut bytes, section, b".rdata\0\0");
        put(
            &mut bytes,
            section + 8,
            &(SECTION_SIZE as u32).to_le_bytes(),
        );
        put(&mut bytes, section + 12, &SECTION_RVA.to_le_bytes());
        put(
            &mut bytes,
            section + 16,
            &(SECTION_SIZE as u32).to_le_bytes(),
        );
        put(
            &mut bytes,
            section + 20,
            &(SECTION_FILE as u32).to_le_bytes(),
        );

        // Inside the section: the import descriptors at 0, the delay-load ones at 0x80, the names
        // from 0x100.
        let mut name_at = 0x100_usize;
        let mut name = |bytes: &mut Vec<u8>, text: &str| {
            let rva = SECTION_RVA + name_at as u32;
            put(bytes, SECTION_FILE + name_at, text.as_bytes());
            name_at += text.len() + 1;
            rva
        };
        for (index, dll) in load.iter().enumerate() {
            let rva = name(&mut bytes, dll);
            put(&mut bytes, SECTION_FILE + index * 20, &[1; 4]);
            put(
                &mut bytes,
                SECTION_FILE + index * 20 + 12,
                &rva.to_le_bytes(),
            );
        }
        for (index, dll) in delayed.iter().enumerate() {
            let rva = name(&mut bytes, dll);
            let at = SECTION_FILE + 0x80 + index * 32;
            put(&mut bytes, at, &1_u32.to_le_bytes());
            put(&mut bytes, at + 4, &rva.to_le_bytes());
        }
        let directories = optional + 112;
        if !load.is_empty() {
            put(&mut bytes, directories + 8, &SECTION_RVA.to_le_bytes());
            put(&mut bytes, directories + 12, &0x80_u32.to_le_bytes());
        }
        if !delayed.is_empty() {
            put(
                &mut bytes,
                directories + 13 * 8,
                &(SECTION_RVA + 0x80).to_le_bytes(),
            );
            put(
                &mut bytes,
                directories + 13 * 8 + 4,
                &0x80_u32.to_le_bytes(),
            );
        }
        bytes
    }

    #[test]
    fn reads_the_dlls_a_program_imports_and_delay_loads() {
        covers!("REL-011");
        let bytes = program(&["KERNEL32.dll", "USER32.dll"], &["dxgi.dll"]);
        assert_eq!(
            imports(&bytes).unwrap(),
            Imports {
                load: vec![String::from("KERNEL32.dll"), String::from("USER32.dll")],
                delayed: vec![String::from("dxgi.dll")],
            }
        );
        assert!(problems(&imports(&bytes).unwrap()).is_empty());
        assert_eq!(imports(&program(&[], &[])).unwrap(), Imports::default());
    }

    #[test]
    fn refuses_a_dll_of_the_visual_cpp_redistributable_and_any_unknown_one() {
        covers!("REL-011");
        for runtime in [
            "VCRUNTIME140.dll",
            "vcruntime140_1.dll",
            "MSVCP140.dll",
            "api-ms-win-crt-runtime-l1-1-0.dll",
            "ucrtbase.dll",
        ] {
            let found = problems(&imports(&program(&["KERNEL32.dll", runtime], &[])).unwrap());
            assert_eq!(found.len(), 1, "{runtime}: {found:?}");
            assert!(found[0].contains("+crt-static"), "{found:?}");
            // Delay-loaded, it fails the same way, only later.
            let found = problems(&imports(&program(&[], &[runtime])).unwrap());
            assert!(found[0].contains("delay-loads"), "{found:?}");
        }
        let found = problems(&imports(&program(&["evil.dll"], &[])).unwrap());
        assert!(found[0].contains("not on the list"), "{found:?}");
        // Names are compared without regard to case.
        assert!(problems(&imports(&program(&["kernel32.DLL"], &[])).unwrap()).is_empty());
    }

    #[test]
    fn a_damaged_or_foreign_file_is_an_error_not_an_answer() {
        covers!("REL-011");
        let good = program(&["KERNEL32.dll"], &[]);
        // Cut anywhere, the file is refused or still read whole, and nothing panics.
        let whole = imports(&good).unwrap();
        for length in 0..good.len() {
            if let Ok(read) = imports(&good[..length]) {
                assert_eq!(read, whole, "cut at {length:#x}");
            }
        }
        assert!(imports(&good[..0x100]).is_err());
        assert!(imports(b"MZ").is_err());
        assert!(imports(b"not a program").is_err());

        // A 32-bit program.
        let mut pe32 = good.clone();
        put(&mut pe32, 0x80 + 24, &0x10b_u16.to_le_bytes());
        assert!(imports(&pe32).unwrap_err().contains("PE32"));

        // A descriptor that names no DLL, and a delay-load one in the virtual-address form.
        let mut nameless = good.clone();
        put(&mut nameless, SECTION_FILE + 12, &0_u32.to_le_bytes());
        assert!(imports(&nameless).unwrap_err().contains("names no DLL"));
        let mut by_address = program(&[], &["dxgi.dll"]);
        put(&mut by_address, SECTION_FILE + 0x80, &0_u32.to_le_bytes());
        assert!(
            imports(&by_address)
                .unwrap_err()
                .contains("virtual address")
        );

        // An import table outside every section.
        let mut outside = good.clone();
        let directories = 0x80 + 24 + 112;
        put(&mut outside, directories + 8, &0x9000_u32.to_le_bytes());
        assert!(imports(&outside).unwrap_err().contains("no section"));

        // A name outside every section.
        let mut name = good.clone();
        put(&mut name, SECTION_FILE + 12, &0xffff_fff0_u32.to_le_bytes());
        assert!(imports(&name).unwrap_err().contains("no section"));

        // A name in the part of a section that the file does not hold (memory the loader fills
        // with zeros): the bytes after the section's data in the file are another thing.
        let mut unheld = good.clone();
        let section = 0x80 + 24 + 112 + 16 * 8;
        put(&mut unheld, section + 16, &0x100_u32.to_le_bytes());
        assert!(imports(&unheld).unwrap_err().contains("no section"));

        // A section that claims more of the file than there is.
        let mut short = good.clone();
        put(&mut short, section + 20, &0xffff_0000_u32.to_le_bytes());
        assert!(imports(&short).is_err());

        // A table that never ends: more descriptors than any program has, all naming one DLL
        // after them.
        let mut endless = program(&["KERNEL32.dll"], &[]);
        let size = 4096 * 20 + 64;
        endless.resize(SECTION_FILE + size, 0);
        put(&mut endless, section + 8, &(size as u32).to_le_bytes());
        put(&mut endless, section + 16, &(size as u32).to_le_bytes());
        let name = 4096 * 20 + 8;
        put(&mut endless, SECTION_FILE + name, b"a.dll\0");
        for index in 0..4096 {
            put(&mut endless, SECTION_FILE + index * 20, &[1; 4]);
            put(
                &mut endless,
                SECTION_FILE + index * 20 + 12,
                &(SECTION_RVA + name as u32).to_le_bytes(),
            );
        }
        assert!(imports(&endless).unwrap_err().contains("no end"));

        // Counts too large to be real.
        let mut sections = good.clone();
        put(&mut sections, 0x80 + 4 + 2, &u16::MAX.to_le_bytes());
        assert!(imports(&sections).unwrap_err().contains("sections"));
        let mut directories_count = good.clone();
        put(
            &mut directories_count,
            0x80 + 24 + 108,
            &u32::MAX.to_le_bytes(),
        );
        assert_eq!(
            imports(&directories_count).unwrap(),
            imports(&good).unwrap()
        );

        // A name that is not printable, or never ends.
        let mut unprintable = good.clone();
        put(&mut unprintable, SECTION_FILE + 0x100, b"KERNEL\x0132.dll");
        assert!(imports(&unprintable).unwrap_err().contains("printable"));
        let mut unended = good;
        put(&mut unended, SECTION_FILE + 0x100, &[b'a'; 0x100]);
        assert!(imports(&unended).is_err());
    }
}
