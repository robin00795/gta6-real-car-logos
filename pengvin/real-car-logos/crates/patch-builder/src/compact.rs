//! Makes the `.carpatch` files smaller: version 3 is version 2, which the Windows installer builds, with the
//! SHA-256 of each part's original bytes in place of these bytes. They are only there to be compared.

use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};

/// The version 3 of a version 2 file.
pub fn compact(file: &[u8]) -> Result<Vec<u8>> {
    let mut rest = file;
    let head = take(&mut rest, 32)?;
    ensure!(head[..12] == *b"CARPATCH\x02\0\0\0", "not a .carpatch file of version 2");
    let mut out = Vec::with_capacity(file.len() / 2);
    out.extend_from_slice(b"CARPATCH\x03\0\0\0");
    out.extend_from_slice(&head[12..]);
    while !rest.is_empty() {
        let part = take(&mut rest, 32)?;
        let number = |at: usize| u64::from_le_bytes(part[at..at + 8].try_into().unwrap());
        let (old, new, starts) = (number(8), number(16), number(24)); // the number of starts: u32, then u32 0
        out.extend_from_slice(part);
        out.extend_from_slice(take(&mut rest, starts.saturating_mul(8))?);
        out.extend_from_slice(&Sha256::digest(take(&mut rest, old)?));
        out.extend_from_slice(take(&mut rest, new)?);
    }
    Ok(out)
}

fn take<'a>(rest: &mut &'a [u8], len: u64) -> Result<&'a [u8]> {
    let (taken, left) = usize::try_from(len).ok().and_then(|n| rest.split_at_checked(n)).context("a .carpatch file is cut short")?;
    *rest = left;
    Ok(taken)
}
