//! Zero-allocation `#![no_std]` decoder for the KMCP v1 snapshot branch
//! dispatch payload delivered by `kern_miri_u_next_case`.
//!
//! Byte-for-byte mirror of `Redox/redox-os/scripts/snapshot_protocol.py`.

#![forbid(unsafe_code)]

pub const MAGIC: [u8; 4] = *b"KMCP";
pub const VERSION: u16 = 1;
pub const HEADER_SIZE: usize = 28;

const FNV1A_OFFSET_BASIS: u64 = 0xCBF2_9CE4_8422_2325;
const FNV1A_PRIME: u64 = 0x0000_0100_0000_01B3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolError {
    Truncated,
    BadMagic,
    UnsupportedVersion(u16),
    NonZeroReserved(u16),
    LengthMismatch { header: usize, actual: usize },
    ChecksumMismatch { expected: u64, actual: u64 },
    UnknownFixtureKind(u8),
    TrailingBytes(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureKind {
    Dir = 1,
    File = 2,
    Symlink = 3,
}

impl FixtureKind {
    fn from_code(code: u8) -> Result<Self, ProtocolError> {
        match code {
            1 => Ok(Self::Dir),
            2 => Ok(Self::File),
            3 => Ok(Self::Symlink),
            other => Err(ProtocolError::UnknownFixtureKind(other)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixtureEntry<'a> {
    pub kind: FixtureKind,
    pub mode: u32,
    pub path: &'a [u8],
    pub data: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CasePayload<'a> {
    pub version: u16,
    pub flags: u16,
    pub rounds: u16,
    pub umask: u32,
    pub case_id: &'a [u8],
    pub profile: &'a [u8],
    pub cwd: &'a [u8],
    pub stdin: &'a [u8],
    argv_count: u16,
    argv_raw: &'a [u8],
    envp_count: u16,
    envp_raw: &'a [u8],
    fixture_count: u16,
    fixtures_raw: &'a [u8],
}

pub fn fnv1a64(data: &[u8]) -> u64 {
    let mut h = FNV1A_OFFSET_BASIS;
    let mut i = 0;
    while i < data.len() {
        h ^= data[i] as u64;
        h = h.wrapping_mul(FNV1A_PRIME);
        i += 1;
    }
    h
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn read_u8(&mut self) -> Result<u8, ProtocolError> {
        let b = *self.buf.get(self.pos).ok_or(ProtocolError::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    fn read_u16(&mut self) -> Result<u16, ProtocolError> {
        let end = self.pos.checked_add(2).ok_or(ProtocolError::Truncated)?;
        let slice = self.buf.get(self.pos..end).ok_or(ProtocolError::Truncated)?;
        self.pos = end;
        Ok(u16::from_le_bytes([slice[0], slice[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, ProtocolError> {
        let end = self.pos.checked_add(4).ok_or(ProtocolError::Truncated)?;
        let slice = self.buf.get(self.pos..end).ok_or(ProtocolError::Truncated)?;
        self.pos = end;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn read_u64(&mut self) -> Result<u64, ProtocolError> {
        let end = self.pos.checked_add(8).ok_or(ProtocolError::Truncated)?;
        let slice = self.buf.get(self.pos..end).ok_or(ProtocolError::Truncated)?;
        self.pos = end;
        Ok(u64::from_le_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]))
    }

    fn read_bytes(&mut self) -> Result<&'a [u8], ProtocolError> {
        let len = self.read_u32()? as usize;
        let end = self.pos.checked_add(len).ok_or(ProtocolError::Truncated)?;
        let slice = self.buf.get(self.pos..end).ok_or(ProtocolError::Truncated)?;
        self.pos = end;
        Ok(slice)
    }

    fn skip_byte_list(&mut self) -> Result<(u16, &'a [u8]), ProtocolError> {
        let count = self.read_u16()?;
        let start = self.pos;
        for _ in 0..count {
            let _ = self.read_bytes()?;
        }
        Ok((count, &self.buf[start..self.pos]))
    }

    fn skip_fixtures(&mut self) -> Result<(u16, &'a [u8]), ProtocolError> {
        let count = self.read_u16()?;
        let start = self.pos;
        for _ in 0..count {
            let kind = self.read_u8()?;
            let _ = FixtureKind::from_code(kind)?;
            let _mode = self.read_u32()?;
            let _path = self.read_bytes()?;
            let _data = self.read_bytes()?;
        }
        Ok((count, &self.buf[start..self.pos]))
    }
}

impl<'a> CasePayload<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, ProtocolError> {
        if bytes.len() < HEADER_SIZE {
            return Err(ProtocolError::Truncated);
        }
        let mut hdr = Cursor::new(&bytes[..HEADER_SIZE]);
        let magic = [hdr.read_u8()?, hdr.read_u8()?, hdr.read_u8()?, hdr.read_u8()?];
        if magic != MAGIC {
            return Err(ProtocolError::BadMagic);
        }
        let version = hdr.read_u16()?;
        if version != VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        let flags = hdr.read_u16()?;
        let rounds = hdr.read_u16()?;
        let reserved = hdr.read_u16()?;
        if reserved != 0 {
            return Err(ProtocolError::NonZeroReserved(reserved));
        }
        let umask = hdr.read_u32()?;
        let total_len = hdr.read_u32()? as usize;
        let expected_checksum = hdr.read_u64()?;
        if total_len != bytes.len() {
            return Err(ProtocolError::LengthMismatch {
                header: total_len,
                actual: bytes.len(),
            });
        }
        let body = &bytes[HEADER_SIZE..];
        let actual_checksum = fnv1a64(body);
        if actual_checksum != expected_checksum {
            return Err(ProtocolError::ChecksumMismatch {
                expected: expected_checksum,
                actual: actual_checksum,
            });
        }

        let mut c = Cursor::new(body);
        let case_id = c.read_bytes()?;
        let profile = c.read_bytes()?;
        let cwd = c.read_bytes()?;
        let stdin = c.read_bytes()?;
        let (argv_count, argv_raw) = c.skip_byte_list()?;
        let (envp_count, envp_raw) = c.skip_byte_list()?;
        let (fixture_count, fixtures_raw) = c.skip_fixtures()?;
        if c.pos != body.len() {
            return Err(ProtocolError::TrailingBytes(body.len() - c.pos));
        }

        Ok(Self {
            version,
            flags,
            rounds,
            umask,
            case_id,
            profile,
            cwd,
            stdin,
            argv_count,
            argv_raw,
            envp_count,
            envp_raw,
            fixture_count,
            fixtures_raw,
        })
    }

    pub fn argv_len(&self) -> usize {
        self.argv_count as usize
    }

    pub fn envp_len(&self) -> usize {
        self.envp_count as usize
    }

    pub fn fixtures_len(&self) -> usize {
        self.fixture_count as usize
    }

    pub fn argv(&self) -> ByteListIter<'a> {
        ByteListIter {
            remaining: self.argv_count,
            cursor: Cursor::new(self.argv_raw),
        }
    }

    pub fn envp(&self) -> ByteListIter<'a> {
        ByteListIter {
            remaining: self.envp_count,
            cursor: Cursor::new(self.envp_raw),
        }
    }

    pub fn fixtures(&self) -> FixtureIter<'a> {
        FixtureIter {
            remaining: self.fixture_count,
            cursor: Cursor::new(self.fixtures_raw),
        }
    }
}

pub struct ByteListIter<'a> {
    remaining: u16,
    cursor: Cursor<'a>,
}

impl<'a> Iterator for ByteListIter<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        self.cursor.read_bytes().ok()
    }
}

pub struct FixtureIter<'a> {
    remaining: u16,
    cursor: Cursor<'a>,
}

impl<'a> Iterator for FixtureIter<'a> {
    type Item = FixtureEntry<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let kind = FixtureKind::from_code(self.cursor.read_u8().ok()?).ok()?;
        let mode = self.cursor.read_u32().ok()?;
        let path = self.cursor.read_bytes().ok()?;
        let data = self.cursor.read_bytes().ok()?;
        Some(FixtureEntry {
            kind,
            mode,
            path,
            data,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_bytes(out: &mut [u8], pos: &mut usize, data: &[u8]) {
        let len = (data.len() as u32).to_le_bytes();
        out[*pos..*pos + 4].copy_from_slice(&len);
        *pos += 4;
        out[*pos..*pos + data.len()].copy_from_slice(data);
        *pos += data.len();
    }

    fn build_sample(buf: &mut [u8; 512]) -> usize {
        let mut pos = HEADER_SIZE;
        push_bytes(buf, &mut pos, b"relibc/fcntl/fcntl");
        push_bytes(buf, &mut pos, b"redox-std");
        push_bytes(buf, &mut pos, b"/tmp/case");
        push_bytes(buf, &mut pos, b"");
        // argv: 2 items
        buf[pos..pos + 2].copy_from_slice(&2u16.to_le_bytes());
        pos += 2;
        push_bytes(buf, &mut pos, b"fcntl");
        push_bytes(buf, &mut pos, b"--check");
        // envp: 1 item
        buf[pos..pos + 2].copy_from_slice(&1u16.to_le_bytes());
        pos += 2;
        push_bytes(buf, &mut pos, b"TZ=UTC");
        // fixtures: 1 file
        buf[pos..pos + 2].copy_from_slice(&1u16.to_le_bytes());
        pos += 2;
        buf[pos] = FixtureKind::File as u8;
        pos += 1;
        buf[pos..pos + 4].copy_from_slice(&0o644u32.to_le_bytes());
        pos += 4;
        push_bytes(buf, &mut pos, b"note.txt");
        push_bytes(buf, &mut pos, b"hello");

        let checksum = fnv1a64(&buf[HEADER_SIZE..pos]);
        buf[0..4].copy_from_slice(&MAGIC);
        buf[4..6].copy_from_slice(&VERSION.to_le_bytes());
        buf[6..8].copy_from_slice(&0u16.to_le_bytes());
        buf[8..10].copy_from_slice(&2u16.to_le_bytes());
        buf[10..12].copy_from_slice(&0u16.to_le_bytes());
        buf[12..16].copy_from_slice(&0o022u32.to_le_bytes());
        buf[16..20].copy_from_slice(&(pos as u32).to_le_bytes());
        buf[20..28].copy_from_slice(&checksum.to_le_bytes());
        pos
    }

    #[test]
    fn round_trip_valid_payload() {
        let mut buf = [0u8; 512];
        let len = build_sample(&mut buf);
        let parsed = CasePayload::parse(&buf[..len]).expect("valid payload");
        assert_eq!(parsed.case_id, b"relibc/fcntl/fcntl");
        assert_eq!(parsed.profile, b"redox-std");
        assert_eq!(parsed.cwd, b"/tmp/case");
        assert_eq!(parsed.rounds, 2);
        assert_eq!(parsed.umask, 0o022);
        assert_eq!(parsed.argv_len(), 2);
        let mut argv = parsed.argv();
        assert_eq!(argv.next(), Some(&b"fcntl"[..]));
        assert_eq!(argv.next(), Some(&b"--check"[..]));
        assert_eq!(argv.next(), None);
        let mut envp = parsed.envp();
        assert_eq!(envp.next(), Some(&b"TZ=UTC"[..]));
        assert_eq!(envp.next(), None);
        let mut fixtures = parsed.fixtures();
        assert_eq!(
            fixtures.next(),
            Some(FixtureEntry {
                kind: FixtureKind::File,
                mode: 0o644,
                path: b"note.txt",
                data: b"hello",
            })
        );
        assert_eq!(fixtures.next(), None);
    }

    #[test]
    fn rejects_corruption_and_truncation() {
        let mut buf = [0u8; 512];
        let len = build_sample(&mut buf);
        assert_eq!(CasePayload::parse(&buf[..10]), Err(ProtocolError::Truncated));
        assert_eq!(
            CasePayload::parse(&buf[..len - 1]),
            Err(ProtocolError::LengthMismatch {
                header: len,
                actual: len - 1
            })
        );

        let mut bad_magic = buf;
        bad_magic[0] = b'X';
        assert_eq!(
            CasePayload::parse(&bad_magic[..len]),
            Err(ProtocolError::BadMagic)
        );

        let mut bad_ver = buf;
        bad_ver[4..6].copy_from_slice(&9u16.to_le_bytes());
        assert_eq!(
            CasePayload::parse(&bad_ver[..len]),
            Err(ProtocolError::UnsupportedVersion(9))
        );

        let mut bad_sum = buf;
        bad_sum[HEADER_SIZE] ^= 0xff;
        assert!(matches!(
            CasePayload::parse(&bad_sum[..len]),
            Err(ProtocolError::ChecksumMismatch { .. })
        ));
    }
}
