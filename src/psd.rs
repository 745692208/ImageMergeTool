use anyhow::{Context, Result, bail, ensure};
use image::{DynamicImage, GrayAlphaImage, GrayImage, RgbImage, RgbaImage};
use std::{
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
};

const SIGNATURE: &[u8; 4] = b"8BPS";
const MAX_DIM: u32 = 30_000;
const MAX_PIXELS: u64 = 250_000_000;
const MAX_DECODED_BYTES: usize = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorMode {
    Gray,
    GrayAlpha,
    Indexed,
    Rgb,
    Rgba,
}

impl ColorMode {
    fn min_out_channels(self) -> usize {
        match self {
            Self::Gray => 1,
            Self::GrayAlpha => 2,
            Self::Indexed | Self::Rgb => 3,
            Self::Rgba => 4,
        }
    }

    fn has_alpha(self) -> bool {
        matches!(self, Self::GrayAlpha | Self::Rgba)
    }
}

struct Header {
    width: u32,
    height: u32,
    channels: u16,
    mode: ColorMode,
    pixels: u64,
}

fn checked_end(pos: u64, len: u64, limit: u64, msg: &'static str) -> Result<u64> {
    pos.checked_add(len)
        .filter(|&end| end <= limit)
        .context(msg)
}

fn check_decoded_bytes(pixels: u64, out_channels: usize) -> Result<usize> {
    pixels
        .checked_mul(out_channels as u64)
        .and_then(|n| usize::try_from(n).ok())
        .filter(|&n| n <= MAX_DECODED_BYTES)
        .context("PSD 解码内存超出处理上限")
}

fn try_alloc_zeroed(len: usize, msg: &'static str) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(len).context(msg)?;
    buf.resize(len, 0);
    Ok(buf)
}

struct PsdReader {
    inner: BufReader<File>,
    pos: u64,
    file_len: u64,
}

impl PsdReader {
    fn new(file: File) -> Result<Self> {
        let file_len = file.metadata().context("无法读取 PSD 文件信息")?.len();
        Ok(Self {
            inner: BufReader::new(file),
            pos: 0,
            file_len,
        })
    }

    fn remaining(&self) -> u64 {
        self.file_len.saturating_sub(self.pos)
    }

    fn read_exact_bounded(&mut self, buf: &mut [u8], limit: u64, msg: &'static str) -> Result<()> {
        let end = checked_end(self.pos, buf.len() as u64, limit, msg)?;
        self.inner.read_exact(buf).context(msg)?;
        self.pos = end;
        Ok(())
    }

    fn read_array<const N: usize>(&mut self, limit: u64, msg: &'static str) -> Result<[u8; N]> {
        let mut buf = [0u8; N];
        self.read_exact_bounded(&mut buf, limit, msg)?;
        Ok(buf)
    }

    fn read_u8(&mut self, limit: u64, msg: &'static str) -> Result<u8> {
        Ok(self.read_array::<1>(limit, msg)?[0])
    }

    fn read_u16(&mut self, limit: u64, msg: &'static str) -> Result<u16> {
        Ok(u16::from_be_bytes(self.read_array::<2>(limit, msg)?))
    }

    fn read_i16(&mut self, limit: u64, msg: &'static str) -> Result<i16> {
        Ok(i16::from_be_bytes(self.read_array::<2>(limit, msg)?))
    }

    fn read_u32(&mut self, limit: u64, msg: &'static str) -> Result<u32> {
        Ok(u32::from_be_bytes(self.read_array::<4>(limit, msg)?))
    }

    fn skip_bounded(&mut self, len: u64, limit: u64, msg: &'static str) -> Result<()> {
        let end = checked_end(self.pos, len, limit, msg)?;
        if len == 0 {
            return Ok(());
        }
        // 已对照 file_len 验证边界，避免依赖 seek 隐式越过 EOF。
        if let Ok(offset) = i64::try_from(len) {
            self.inner.seek_relative(offset).context(msg)?;
        } else {
            self.inner.seek(SeekFrom::Start(end)).context(msg)?;
        }
        self.pos = end;
        Ok(())
    }
}

pub fn is_psd(path: &Path) -> bool {
    path.extension()
        .and_then(|v| v.to_str())
        .is_some_and(|v| v.eq_ignore_ascii_case("psd"))
}

fn parse_header(reader: &mut PsdReader) -> Result<Header> {
    let buf = reader.read_array::<26>(reader.file_len, "不是有效的 PSD 文件")?;
    ensure!(&buf[0..4] == SIGNATURE, "不是有效的 PSD 文件");

    let version = u16::from_be_bytes([buf[4], buf[5]]);
    match version {
        1 => {}
        2 => bail!("暂不支持 PSB 大文档格式，请先另存为 8 位 PSD"),
        v => bail!("暂不支持该 PSD 版本（v{v}）"),
    }
    ensure!(buf[6..12] == [0; 6], "PSD 文件头已损坏");

    let channels = u16::from_be_bytes([buf[12], buf[13]]);
    let height = u32::from_be_bytes([buf[14], buf[15], buf[16], buf[17]]);
    let width = u32::from_be_bytes([buf[18], buf[19], buf[20], buf[21]]);
    let depth = u16::from_be_bytes([buf[22], buf[23]]);
    let color_mode = u16::from_be_bytes([buf[24], buf[25]]);

    ensure!((1..=56).contains(&channels), "PSD 文件通道数无效");
    ensure!(width > 0 && height > 0, "PSD 文件已损坏或缺少有效像素");
    ensure!(
        width <= MAX_DIM && height <= MAX_DIM,
        "PSD 尺寸超出标准 PSD 范围"
    );
    ensure!(depth == 8, "暂不支持 {depth} 位 PSD，请使用 8 位通道图");

    let mode = match (color_mode, channels) {
        (1, 1) => ColorMode::Gray,
        (1, 2) => ColorMode::GrayAlpha,
        (2, 1) => ColorMode::Indexed,
        (3, 3) => ColorMode::Rgb,
        (3, 4) => ColorMode::Rgba,
        (3, c) if c < 3 => bail!("PSD 文件缺少有效颜色通道"),
        (1, c) if c > 2 => bail!("暂不支持含额外通道/专色通道的 PSD（当前 {c} 通道）"),
        (2, c) if c > 1 => bail!("暂不支持含额外通道/专色通道的 PSD（当前 {c} 通道）"),
        (3, c) if c > 4 => bail!("暂不支持含额外通道/专色通道的 PSD（当前 {c} 通道）"),
        _ => bail!("暂不支持该 PSD 颜色模式（仅支持 8 位 RGB、灰度和索引色）"),
    };

    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .filter(|&p| p <= MAX_PIXELS)
        .context("PSD 像素数量超出处理上限")?;
    check_decoded_bytes(pixels, mode.min_out_channels())?;

    Ok(Header {
        width,
        height,
        channels,
        mode,
        pixels,
    })
}

fn read_color_mode_data(reader: &mut PsdReader, mode: ColorMode) -> Result<Option<[u8; 768]>> {
    let file_len = reader.file_len;
    let color_len = u64::from(reader.read_u32(file_len, "PSD 颜色模式数据段不完整")?);
    let _color_end = checked_end(reader.pos, color_len, file_len, "PSD 颜色模式数据长度越界")?;
    if mode == ColorMode::Indexed {
        ensure!(color_len == 768, "PSD 索引色颜色表无效");
        let mut table = [0u8; 768];
        reader.read_exact_bounded(&mut table, file_len, "PSD 索引色颜色表不完整")?;
        Ok(Some(table))
    } else {
        ensure!(color_len == 0, "PSD 颜色模式数据无效");
        Ok(None)
    }
}

fn read_image_resources(reader: &mut PsdReader, mode: ColorMode) -> Result<Option<u8>> {
    let file_len = reader.file_len;
    let res_len = u64::from(reader.read_u32(file_len, "PSD 图像资源段不完整")?);
    let res_end = checked_end(reader.pos, res_len, file_len, "PSD 图像资源段长度越界")?;
    let mut transparent_index = None;
    while reader.pos < res_end {
        let sig = reader.read_array::<4>(res_end, "PSD 图像资源块不完整")?;
        let is_adobe = sig == *b"8BIM";
        ensure!(
            is_adobe || matches!(&sig, b"MeSa" | b"AgHg" | b"DCSR" | b"PHUT"),
            "PSD 图像资源签名无效"
        );
        let id = reader.read_u16(res_end, "PSD 图像资源块不完整")?;
        let name_len = u64::from(reader.read_u8(res_end, "PSD 图像资源块名称不完整")?);
        let name_pad = (1 + name_len) % 2;
        reader.skip_bounded(
            name_len + name_pad,
            res_end,
            "PSD 图像资源块名称长度越界",
        )?;
        let data_size = u64::from(reader.read_u32(res_end, "PSD 图像资源块长度不完整")?);
        let data_end = checked_end(reader.pos, data_size, res_end, "PSD 图像资源块长度越界")?;
        if is_adobe && id == 1057 {
            ensure!(data_size >= 5, "PSD 版本信息资源已损坏");
            let info = reader.read_array::<5>(data_end, "PSD 版本信息资源不完整")?;
            ensure!(
                info[4] != 0,
                "该 PSD 未开启「最大化兼容」，缺少可用的合成图像，请在 Photoshop 中重新保存"
            );
            reader.skip_bounded(data_size - 5, data_end, "PSD 版本信息资源越界")?;
        } else if is_adobe && id == 1047 {
            ensure!(data_size >= 2, "PSD 透明色索引资源已损坏");
            let idx = reader.read_u16(data_end, "PSD 透明色索引资源不完整")?;
            if mode == ColorMode::Indexed {
                ensure!(idx < 256, "PSD 透明色索引无效");
                transparent_index = Some(idx as u8);
            }
            reader.skip_bounded(data_size - 2, data_end, "PSD 透明色索引资源越界")?;
        } else {
            reader.skip_bounded(data_size, data_end, "PSD 图像资源块越界")?;
        }
        // 仅在块未贴齐段尾时读取偶对齐填充字节，防止吞掉下一段首字节。
        if data_size % 2 == 1 && reader.pos < res_end {
            reader.skip_bounded(1, res_end, "PSD 图像资源块填充不完整")?;
        }
    }
    Ok(transparent_index)
}

fn read_layer_mask_info(reader: &mut PsdReader, mode: ColorMode) -> Result<bool> {
    let file_len = reader.file_len;
    let lm_len = u64::from(reader.read_u32(file_len, "PSD 图层信息段不完整")?);
    let lm_end = checked_end(reader.pos, lm_len, file_len, "PSD 图层信息段长度越界")?;
    let has_merged_transparency = if lm_len == 0 {
        false
    } else {
        ensure!(lm_len >= 4, "PSD 图层信息段已损坏");
        let layer_info_len = u64::from(reader.read_u32(lm_end, "PSD 图层信息段不完整")?);
        ensure!(layer_info_len <= lm_len - 4, "PSD 图层信息段长度越界");
        if layer_info_len == 0 {
            false
        } else {
            ensure!(
                layer_info_len >= 2 && layer_info_len % 2 == 0,
                "PSD 图层信息段已损坏"
            );
            let layer_count = reader.read_i16(lm_end, "PSD 图层信息段不完整")?;
            layer_count < 0
        }
    };
    let skip_lm = lm_end - reader.pos;
    reader.skip_bounded(skip_lm, lm_end, "PSD 图层信息段长度越界")?;
    ensure!(
        !has_merged_transparency || mode.has_alpha(),
        "PSD 图层透明标记与通道数量不一致"
    );
    Ok(has_merged_transparency)
}

fn decode_packbits_row(src: &[u8], dst: &mut [u8]) -> Result<()> {
    let mut i = 0usize;
    let mut out = 0usize;
    while i < src.len() {
        let control = src[i];
        i += 1;
        if control == 128 {
            continue;
        }
        if control < 128 {
            let count = usize::from(control) + 1;
            let src_end = i
                .checked_add(count)
                .filter(|&end| end <= src.len())
                .context("PSD 图像压缩数据损坏或不完整")?;
            let dst_end = out
                .checked_add(count)
                .filter(|&end| end <= dst.len())
                .context("PSD 图像压缩数据损坏或不完整")?;
            dst[out..dst_end].copy_from_slice(&src[i..src_end]);
            i = src_end;
            out = dst_end;
        } else {
            let count = 257 - usize::from(control);
            ensure!(i < src.len(), "PSD 图像压缩数据损坏或不完整");
            let value = src[i];
            i += 1;
            let dst_end = out
                .checked_add(count)
                .filter(|&end| end <= dst.len())
                .context("PSD 图像压缩数据损坏或不完整")?;
            dst[out..dst_end].fill(value);
            out = dst_end;
        }
    }
    ensure!(out == dst.len(), "PSD 图像压缩数据损坏或不完整");
    Ok(())
}

#[derive(Clone, Copy)]
enum PixelFormat<'a> {
    Interleaved {
        channels: usize,
        channel: usize,
    },
    Indexed {
        palette: &'a [u8; 768],
        transparent_index: Option<u8>,
    },
}

fn write_row(out: &mut [u8], row_buf: &[u8], y: usize, width: usize, fmt: PixelFormat<'_>) {
    match fmt {
        PixelFormat::Indexed {
            palette,
            transparent_index: Some(ti),
        } => {
            let row_base = y * width * 4;
            for (x, &idx) in row_buf.iter().enumerate() {
                let i = usize::from(idx);
                let dst = row_base + x * 4;
                out[dst] = palette[i];
                out[dst + 1] = palette[256 + i];
                out[dst + 2] = palette[512 + i];
                out[dst + 3] = if idx == ti { 0 } else { 255 };
            }
        }
        PixelFormat::Indexed {
            palette,
            transparent_index: None,
        } => {
            let row_base = y * width * 3;
            for (x, &idx) in row_buf.iter().enumerate() {
                let i = usize::from(idx);
                let dst = row_base + x * 3;
                out[dst] = palette[i];
                out[dst + 1] = palette[256 + i];
                out[dst + 2] = palette[512 + i];
            }
        }
        PixelFormat::Interleaved { channels, channel } => {
            let row_base = y * width * channels;
            for (x, &val) in row_buf.iter().enumerate() {
                out[row_base + x * channels + channel] = val;
            }
        }
    }
}

fn unmatte(c: u8, a: u8) -> u8 {
    if a == 0 || a == 255 {
        return c;
    }
    let a = i32::from(a);
    let v = (i32::from(c) + a - 255) * 255;
    if v <= 0 {
        return 0;
    }
    ((v + a / 2) / a).min(255) as u8
}

fn read_image_data(
    reader: &mut PsdReader,
    header: &Header,
    palette: Option<&[u8; 768]>,
    transparent_index: Option<u8>,
    has_merged_transparency: bool,
) -> Result<Vec<u8>> {
    let out_channels = if header.mode == ColorMode::Indexed {
        if transparent_index.is_some() { 4 } else { 3 }
    } else {
        header.mode.min_out_channels()
    };
    let out_bytes = check_decoded_bytes(header.pixels, out_channels)?;

    let file_len = reader.file_len;
    let compression = reader.read_u16(file_len, "PSD 图像数据不完整")?;
    let remaining = reader.remaining();
    let width = header.width as usize;
    let height = header.height as usize;
    let channels = usize::from(header.channels);

    let mut out = match compression {
        0 => {
            let expected_raw = u64::from(header.channels)
                .checked_mul(header.pixels)
                .context("PSD 图像数据长度溢出")?;
            ensure!(
                remaining >= expected_raw,
                "PSD 图像数据长度不足（需要 {expected_raw} 字节，仅剩 {remaining} 字节）"
            );
            let mut out = try_alloc_zeroed(out_bytes, "PSD 解码内存不足")?;
            let mut row_buf = try_alloc_zeroed(width, "PSD 解码内存不足")?;
            for ch in 0..channels {
                let fmt = match palette {
                    Some(pal) => PixelFormat::Indexed {
                        palette: pal,
                        transparent_index,
                    },
                    None => PixelFormat::Interleaved {
                        channels: out_channels,
                        channel: ch,
                    },
                };
                for y in 0..height {
                    reader.read_exact_bounded(&mut row_buf, file_len, "PSD 图像数据不完整")?;
                    write_row(&mut out, &row_buf, y, width, fmt);
                }
            }
            out
        }
        1 => {
            let total_rows = channels.checked_mul(height).context("PSD 图像行数溢出")?;
            let table_bytes = (total_rows as u64)
                .checked_mul(2)
                .context("PSD 图像行长表长度溢出")?;
            ensure!(
                remaining >= table_bytes,
                "PSD 图像压缩行长表长度不足（需要 {table_bytes} 字节，仅剩 {remaining} 字节）"
            );

            let mut row_lens = Vec::new();
            row_lens
                .try_reserve_exact(total_rows)
                .context("PSD 解码内存不足")?;
            let min_row_len = 2 * width.div_ceil(128);
            let mut max_row_len = 0usize;
            let mut total_rle = 0u64;
            for _ in 0..total_rows {
                let len = usize::from(reader.read_u16(file_len, "PSD 图像压缩行长表不完整")?);
                ensure!(len >= min_row_len, "PSD 图像压缩数据损坏或不完整");
                max_row_len = max_row_len.max(len);
                total_rle = total_rle
                    .checked_add(len as u64)
                    .context("PSD 图像压缩数据长度溢出")?;
                row_lens.push(len);
            }
            let data_remaining = remaining - table_bytes;
            ensure!(
                total_rle <= data_remaining,
                "PSD 图像压缩数据长度不足（需要 {total_rle} 字节，仅剩 {data_remaining} 字节）"
            );

            let mut out = try_alloc_zeroed(out_bytes, "PSD 解码内存不足")?;
            let mut row_buf = try_alloc_zeroed(width, "PSD 解码内存不足")?;
            let mut rle_buf = try_alloc_zeroed(max_row_len, "PSD 解码内存不足")?;
            for ch in 0..channels {
                let fmt = match palette {
                    Some(pal) => PixelFormat::Indexed {
                        palette: pal,
                        transparent_index,
                    },
                    None => PixelFormat::Interleaved {
                        channels: out_channels,
                        channel: ch,
                    },
                };
                for y in 0..height {
                    let row_len = row_lens[ch * height + y];
                    reader.read_exact_bounded(
                        &mut rle_buf[..row_len],
                        file_len,
                        "PSD 图像压缩数据不完整",
                    )?;
                    decode_packbits_row(&rle_buf[..row_len], &mut row_buf)?;
                    write_row(&mut out, &row_buf, y, width, fmt);
                }
            }
            out
        }
        2 | 3 => bail!("暂不支持 ZIP 压缩的 PSD，请重新保存为常规或 RLE 压缩的 8 位 PSD"),
        other => bail!("PSD 图像压缩格式无效（类型 {other}）"),
    };

    if has_merged_transparency {
        match header.mode {
            ColorMode::Rgba => {
                for pixel in out.chunks_exact_mut(4) {
                    let a = pixel[3];
                    pixel[0] = unmatte(pixel[0], a);
                    pixel[1] = unmatte(pixel[1], a);
                    pixel[2] = unmatte(pixel[2], a);
                }
            }
            ColorMode::GrayAlpha => {
                for pixel in out.chunks_exact_mut(2) {
                    pixel[0] = unmatte(pixel[0], pixel[1]);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

pub fn dimensions(path: &Path) -> Result<(u32, u32)> {
    let file = File::open(path).with_context(|| format!("无法读取 {}", path.display()))?;
    let mut reader = PsdReader::new(file)?;
    let header = parse_header(&mut reader)?;
    Ok((header.width, header.height))
}

pub fn open(path: &Path) -> Result<DynamicImage> {
    let file = File::open(path).with_context(|| format!("无法读取 {}", path.display()))?;
    let mut reader = PsdReader::new(file)?;
    let header = parse_header(&mut reader)?;
    let palette = read_color_mode_data(&mut reader, header.mode)?;
    let transparent_index = read_image_resources(&mut reader, header.mode)?;
    let has_merged_transparency = read_layer_mask_info(&mut reader, header.mode)?;
    let raw = read_image_data(
        &mut reader,
        &header,
        palette.as_ref(),
        transparent_index,
        has_merged_transparency,
    )?;

    let (width, height) = (header.width, header.height);
    match (header.mode, transparent_index) {
        (ColorMode::Gray, _) => GrayImage::from_raw(width, height, raw).map(DynamicImage::ImageLuma8),
        (ColorMode::GrayAlpha, _) => {
            GrayAlphaImage::from_raw(width, height, raw).map(DynamicImage::ImageLumaA8)
        }
        (ColorMode::Indexed, Some(_)) | (ColorMode::Rgba, _) => {
            RgbaImage::from_raw(width, height, raw).map(DynamicImage::ImageRgba8)
        }
        (ColorMode::Indexed, None) | (ColorMode::Rgb, _) => {
            RgbImage::from_raw(width, height, raw).map(DynamicImage::ImageRgb8)
        }
    }
    .context("PSD 图像缓冲区尺寸不匹配")
}
