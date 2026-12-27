//! Compressed logs are immutable archives. Stamps and fingerprints describe
//! the physical file; parser offsets and viewer ranges describe decoded bytes.

use super::*;
use crate::discover::Compression;

const MAX_DECODED_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_WINDOW_LOG: u32 = 26; // 64 MiB, independent of the advertised frame size.

pub(super) fn decoder(file: File, compression: Compression) -> Result<Box<dyn Read>, CoreError> {
    match compression {
        Compression::Zstd => {
            let mut reader = zstd::Decoder::new(file).map_err(ingest::read_failed)?;
            reader
                .window_log_max(MAX_WINDOW_LOG)
                .map_err(ingest::read_failed)?;
            Ok(Box::new(reader))
        }
        // A gzip file may hold several members, one after the other.
        Compression::Gzip => Ok(Box::new(flate2::read::MultiGzDecoder::new(file))),
    }
}

// Verify the entire stream before replacing a valid generation. In particular,
// a truncated last frame must not leave a partially indexed session behind.
pub(super) fn decoded_size(file: &mut File, compression: Compression) -> Result<u64, SyncFailure> {
    file.rewind().map_err(ingest::read_failed)?;
    let mut reader = decoder(file.try_clone().map_err(ingest::read_failed)?, compression)?;
    let mut buffer = vec![0; READ_BUFFER_BYTES];
    let mut size = 0;
    loop {
        cancellation::check().map_err(SyncFailure::Abort)?;
        let n = reader.read(&mut buffer).map_err(ingest::read_failed)?;
        if n == 0 {
            return Ok(size);
        }
        size += n as u64;
        if size > MAX_DECODED_BYTES {
            return Err(ingest::read_failed(io::ErrorKind::InvalidData.into()).into());
        }
    }
}

/// Reads `ranges`, which start in ascending order and do not overlap, in one
/// pass: every range needs the bytes before it decoded. `None` when the file
/// changed since the cache read it.
pub(super) fn read_ranges(
    mut file: File,
    compression: Compression,
    cursor: &Cursor,
    ranges: &[ByteRange],
) -> Result<Option<Vec<Vec<u8>>>, CoreError> {
    let stamp = FileStamp::of(&file.metadata().map_err(ingest::read_failed)?);
    if cursor.stamp != Some(stamp)
        || ingest::fingerprint(&mut file, stamp.size).map_err(ingest::read_failed)?
            != cursor.fingerprint
    {
        return Ok(None);
    }
    file.rewind().map_err(ingest::read_failed)?;
    let mut reader = decoder(file, compression)?;
    let mut position = 0;
    let mut buffer = vec![0; READ_BUFFER_BYTES];
    let mut contents = Vec::with_capacity(ranges.len());
    for range in ranges {
        while position < range.start {
            cancellation::check()?;
            let n = (range.start - position).min(READ_BUFFER_BYTES as u64) as usize;
            reader
                .read_exact(&mut buffer[..n])
                .map_err(ingest::read_failed)?;
            position += n as u64;
        }
        let mut bytes = vec![0; (range.end - range.start) as usize];
        reader.read_exact(&mut bytes).map_err(ingest::read_failed)?;
        position = range.end;
        contents.push(bytes);
    }
    Ok(Some(contents))
}
