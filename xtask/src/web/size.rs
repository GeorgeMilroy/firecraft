//! The size budget of the WebAssembly module (ARC-065): at most 16 MiB as served uncompressed and
//! 5 MiB with Brotli compression, and the build fails outright beyond 24 MiB uncompressed.

use std::io::Write;

const MIB: usize = 1024 * 1024;

/// The budgets of ARC-065.
pub struct Budgets {
    pub uncompressed: usize,
    pub brotli: usize,
    /// Beyond this, the build itself fails.
    pub limit: usize,
}

pub const BUDGETS: Budgets = Budgets {
    uncompressed: 16 * MIB,
    brotli: 5 * MIB,
    limit: 24 * MIB,
};

/// Brotli at the settings a static host uses for files compressed ahead of time: the highest
/// quality and a 4 MiB window.
const QUALITY: i32 = 11;
const WINDOW_BITS: i32 = 22;

pub struct Measured {
    pub uncompressed: usize,
    pub brotli: usize,
}

/// Counts the bytes written to it.
struct Counter(usize);

impl Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn measure(module: &[u8]) -> Result<Measured, String> {
    let params = brotli::enc::BrotliEncoderParams {
        quality: QUALITY,
        lgwin: WINDOW_BITS,
        size_hint: module.len(),
        ..Default::default()
    };
    let mut counter = Counter(0);
    let mut reader = module;
    brotli::BrotliCompress(&mut reader, &mut counter, &params)
        .map_err(|error| format!("cannot compress the module with Brotli: {error}"))?;
    Ok(Measured {
        uncompressed: module.len(),
        brotli: counter.0,
    })
}

/// Bytes as MiB with two decimals, in integer arithmetic.
fn mib(bytes: usize) -> String {
    let hundredths = bytes.saturating_mul(100) / MIB;
    format!("{}.{:02} MiB", hundredths / 100, hundredths % 100)
}

pub fn report(measured: &Measured) -> String {
    format!(
        "WebAssembly module: {} bytes ({}) of {}; with Brotli {} bytes ({}) of {}; the build \
         fails beyond {}",
        measured.uncompressed,
        mib(measured.uncompressed),
        mib(BUDGETS.uncompressed),
        measured.brotli,
        mib(measured.brotli),
        mib(BUDGETS.brotli),
        mib(BUDGETS.limit)
    )
}

/// What exceeds a budget.
pub fn problems(measured: &Measured, budgets: &Budgets) -> Vec<String> {
    let mut problems = Vec::new();
    if measured.uncompressed > budgets.uncompressed {
        problems.push(format!(
            "the module is {}, over its budget of {} (ARC-065)",
            mib(measured.uncompressed),
            mib(budgets.uncompressed)
        ));
    }
    if measured.brotli > budgets.brotli {
        problems.push(format!(
            "the module is {} with Brotli, over its budget of {} (ARC-065)",
            mib(measured.brotli),
            mib(budgets.brotli)
        ));
    }
    problems
}

/// The hard limit, checked by the build itself.
pub fn over_limit(uncompressed: usize) -> Option<String> {
    (uncompressed > BUDGETS.limit).then(|| {
        format!(
            "the module is {}, beyond the limit of {} at which the build fails (ARC-065)",
            mib(uncompressed),
            mib(BUDGETS.limit)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{BUDGETS, MIB, Measured, measure, mib, over_limit, problems};
    use firecraft_testkit::covers;

    #[test]
    fn a_module_within_both_budgets_passes() {
        covers!("ARC-065");
        let measured = Measured {
            uncompressed: 16 * MIB,
            brotli: 5 * MIB,
        };
        assert!(problems(&measured, &BUDGETS).is_empty());
        assert_eq!(over_limit(24 * MIB), None);
    }

    #[test]
    fn a_module_over_either_budget_fails_and_beyond_the_limit_fails_the_build() {
        covers!("ARC-065");
        let over = Measured {
            uncompressed: 16 * MIB + 1,
            brotli: 5 * MIB + 1,
        };
        assert_eq!(problems(&over, &BUDGETS).len(), 2);
        assert!(over_limit(24 * MIB + 1).is_some());
    }

    #[test]
    fn measures_the_compressed_size() {
        covers!("ARC-065");
        let repetitive = vec![7_u8; MIB];
        let measured = measure(&repetitive).unwrap();
        assert_eq!(measured.uncompressed, MIB);
        assert!(
            measured.brotli > 0 && measured.brotli < 1024,
            "{}",
            measured.brotli
        );
        assert_eq!(mib(MIB + MIB / 2), "1.50 MiB");
    }
}
