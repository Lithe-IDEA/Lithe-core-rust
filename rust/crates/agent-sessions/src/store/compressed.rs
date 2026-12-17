//! Zstandard logs are immutable archives. Stamps and fingerprints describe
//! the physical file; parser offsets and viewer ranges describe decoded bytes.

use super::*;

const MAX_DECODED_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_WINDOW_LOG: u32 = 26; // 64 MiB, independent of the advertised frame size.

pub(super) fn decoder(file: File) -> Result<impl Read, CoreError> {
    let mut reader = zstd::Decoder::new(file).map_err(ingest::read_failed)?;
    reader
        .window_log_max(MAX_WINDOW_LOG)
        .map_err(ingest::read_failed)?;
    Ok(reader)
}

// Verify the entire stream before replacing a valid generation. In particular,
// a truncated last frame must not leave a partially indexed session behind.
pub(super) fn decoded_size(file: &mut File) -> Result<u64, SyncFailure> {
    file.rewind().map_err(ingest::read_failed)?;
    let mut reader = decoder(file.try_clone().map_err(ingest::read_failed)?)?;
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

pub(super) fn read_range(
    mut file: File,
    cursor: &Cursor,
    range: ByteRange,
) -> Result<Option<Vec<u8>>, CoreError> {
    let stamp = FileStamp::of(&file.metadata().map_err(ingest::read_failed)?);
    if cursor.stamp != Some(stamp)
        || ingest::fingerprint(&mut file, stamp.size).map_err(ingest::read_failed)?
            != cursor.fingerprint
    {
        return Ok(None);
    }
    file.rewind().map_err(ingest::read_failed)?;
    let mut reader = decoder(file)?;
    let mut skip = range.start;
    let mut buffer = vec![0; READ_BUFFER_BYTES];
    while skip > 0 {
        cancellation::check()?;
        let n = skip.min(READ_BUFFER_BYTES as u64) as usize;
        reader
            .read_exact(&mut buffer[..n])
            .map_err(ingest::read_failed)?;
        skip -= n as u64;
    }
    let mut bytes = vec![0; (range.end - range.start) as usize];
    reader.read_exact(&mut bytes).map_err(ingest::read_failed)?;
    Ok(Some(bytes))
}
