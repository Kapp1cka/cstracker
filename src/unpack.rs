use std::io::{self, BufRead, Error, ErrorKind, Read, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Dem,
    Gzip,
    Bzip2,
    Zstd,
}

/// Tell the format from the first bytes, file extensions can lie.
pub fn detect(reader: &mut impl BufRead) -> io::Result<Format> {
    let head = reader.fill_buf()?;
    let formats: [(&[u8], Format); 4] = [
        (b"PBDEMS2\0", Format::Dem),
        (&[0x1f, 0x8b], Format::Gzip),
        (b"BZh", Format::Bzip2),
        (&[0x28, 0xb5, 0x2f, 0xfd], Format::Zstd),
    ];
    formats
        .into_iter()
        .find(|(magic, _)| head.starts_with(magic))
        .map(|(_, format)| format)
        .ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidData,
                "not a CS2 demo or a .gz, .bz2 or .zst archive",
            )
        })
}

/// Copy the demo inside `reader` to `out`, decompressing it if needed.
pub fn unpack(mut reader: impl BufRead, format: Format, out: &mut impl Write) -> io::Result<()> {
    match format {
        Format::Dem => copy(reader, out),
        Format::Gzip => copy(flate2::bufread::MultiGzDecoder::new(reader), out),
        Format::Bzip2 => copy(bzip2::bufread::MultiBzDecoder::new(reader), out),
        Format::Zstd => {
            // The decoder stops after one frame, an archive can hold several.
            while !reader.fill_buf()?.is_empty() {
                let frame = ruzstd::decoding::StreamingDecoder::new(&mut reader)
                    .map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
                copy(frame, out)?;
            }
            Ok(())
        }
    }
}

fn copy(mut from: impl Read, to: &mut impl Write) -> io::Result<()> {
    io::copy(&mut from, to).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archives(data: &[u8]) -> [(Format, Vec<u8>); 3] {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), Default::default());
        gz.write_all(data).unwrap();
        let mut bz = bzip2::write::BzEncoder::new(Vec::new(), Default::default());
        bz.write_all(data).unwrap();
        let level = ruzstd::encoding::CompressionLevel::Fastest;
        [
            (Format::Gzip, gz.finish().unwrap()),
            (Format::Bzip2, bz.finish().unwrap()),
            (Format::Zstd, ruzstd::encoding::compress_to_vec(data, level)),
        ]
    }

    #[test]
    fn unpacks_every_format_and_rejects_cut_off_files() {
        let data: Vec<u8> = (0..300_000u32)
            .flat_map(|i| (i / 7).to_le_bytes())
            .collect();
        for (format, archive) in archives(&data) {
            assert_eq!(detect(&mut archive.as_slice()).unwrap(), format);

            let two_parts = [archive.clone(), archive.clone()].concat();
            let mut out = Vec::new();
            unpack(two_parts.as_slice(), format, &mut out).unwrap();
            assert!(out == [data.clone(), data.clone()].concat(), "{format:?}");

            let cut = &archive[..archive.len() / 2];
            assert!(unpack(cut, format, &mut Vec::new()).is_err(), "{format:?}");
        }
        assert!(detect(&mut b"hello".as_slice()).is_err());
    }
}
