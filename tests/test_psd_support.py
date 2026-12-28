import ctypes
import os
import struct
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from PIL import Image

from src.ImageMergeTool import App, FLIP_EXTENSIONS, SUPPORTED_EXTENSIONS, _is_same_file, _open_image, core


def _packbits_literal(row: bytes) -> bytes:
    """将单行像素编码为最简单的 PackBits 字面量段。"""
    assert 1 <= len(row) <= 128
    return bytes([len(row) - 1]) + row


def _build_psd_resource(res_id: int, data: bytes, name: bytes = b"") -> bytes:
    """按 Adobe 8BIM Image Resource Block 格式构造单条资源记录。"""
    pascal_name = bytes([len(name)]) + name
    if len(pascal_name) % 2 == 1:
        pascal_name += b"\x00"
    pad = b"\x00" if len(data) % 2 == 1 else b""
    return b"8BIM" + struct.pack(">H", res_id) + pascal_name + struct.pack(">I", len(data)) + data + pad


def _build_psd(
    width: int,
    height: int,
    channels: int,
    depth: int,
    color_mode: int,
    planes: list[bytes] | None,
    *,
    compression: int = 0,
    version: int = 1,
    color_mode_data: bytes = b"",
    resources: bytes = b"",
    raw_image_data: bytes | None = None,
) -> bytes:
    """按 Adobe 8BPS 规范构造最小合法 PSD 二进制数据。"""
    header = struct.pack(
        ">4sH6sHIIHH",
        b"8BPS",
        version,
        b"\x00" * 6,
        channels,
        height,
        width,
        depth,
        color_mode,
    )
    sec_color = struct.pack(">I", len(color_mode_data)) + color_mode_data
    sec_res = struct.pack(">I", len(resources)) + resources
    sec_layer = struct.pack(">I", 0)
    if raw_image_data is not None:
        return header + sec_color + sec_res + sec_layer + raw_image_data
    if planes is None:
        return header + sec_color + sec_res + sec_layer
    if compression == 0:
        img_data = b"".join(planes)
    elif compression == 1:
        encoded_rows = []
        byte_counts = []
        for plane in planes:
            for y in range(height):
                row = _packbits_literal(plane[y * width : (y + 1) * width])
                byte_counts.append(len(row))
                encoded_rows.append(row)
        img_data = struct.pack(f">{len(byte_counts)}H", *byte_counts) + b"".join(encoded_rows)
    else:
        img_data = b"\x78\x9c\x03\x00\x00\x00\x00\x01"
    sec_img = struct.pack(">H", compression) + img_data
    return header + sec_color + sec_res + sec_layer + sec_img


def _write_rgb_psd(
    path: Path,
    pixels: list[tuple[int, int, int]],
    size: tuple[int, int],
    *,
    compression: int = 0,
    resources: bytes = b"",
) -> None:
    w, h = size
    planes = [bytes(p[i] for p in pixels) for i in range(3)]
    path.write_bytes(_build_psd(w, h, 3, 8, 3, planes, compression=compression, resources=resources))


def _write_rgba_psd(
    path: Path,
    pixels: list[tuple[int, int, int, int]],
    size: tuple[int, int],
    *,
    compression: int = 0,
    resources: bytes = b"",
) -> None:
    w, h = size
    planes = [bytes(p[i] for p in pixels) for i in range(4)]
    path.write_bytes(_build_psd(w, h, 4, 8, 3, planes, compression=compression, resources=resources))


def _write_indexed_psd(
    path: Path,
    indices: bytes,
    size: tuple[int, int],
    palette_rgb: list[tuple[int, int, int]],
    *,
    transparent_index: int | None = None,
    resources: bytes = b"",
) -> None:
    w, h = size
    padded = palette_rgb + [(0, 0, 0)] * (256 - len(palette_rgb))
    pal_data = b"".join(bytes(c[i] for c in padded) for i in range(3))
    res = resources
    if transparent_index is not None:
        res += _build_psd_resource(1047, struct.pack(">H", transparent_index))
    path.write_bytes(_build_psd(w, h, 1, 8, 2, [indices], color_mode_data=pal_data, resources=res))


class _DummyVar:
    def __init__(self, value):
        self._value = value

    def get(self):
        return self._value


def _make_headless_app(
    select_images,
    *,
    tab_index=0,
    name="New",
    fmt="PNG",
    b_OkOpen=0,
    b_DelOldFile=0,
    b_create_folder=0,
    b_add_date=0,
    b_add_index=0,
):
    app = App.__new__(App)
    app.core = core()
    app.select_images = list(select_images)
    app.tab_index = _DummyVar(tab_index)
    app.name = _DummyVar(name)
    app.format = _DummyVar(fmt)
    app.b_OkOpen = _DummyVar(b_OkOpen)
    app.b_DelOldFile = _DummyVar(b_DelOldFile)
    app.b_create_folder = _DummyVar(b_create_folder)
    app.b_add_date = _DummyVar(b_add_date)
    app.b_add_index = _DummyVar(b_add_index)
    return app


def _read_pixels(img: Image.Image) -> list:
    w, h = img.size
    return [img.getpixel((x, y)) for y in range(h) for x in range(w)]


class PsdSupportTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.tool = core()

    def test_extensions_include_psd(self):
        self.assertIn(".psd", SUPPORTED_EXTENSIONS)
        self.assertIn(".psd", FLIP_EXTENSIONS)

    def test_get_dir_images_path_filters_and_sorts(self):
        for name in ("img10.psd", "img2.PNG", "img1.jpg", "notes.txt", "readme.md"):
            (self.folder / name).write_bytes(b"placeholder")
        (self.folder / "New").mkdir()
        self.assertEqual(
            self.tool.get_dir_images_path(self.folder),
            ["img1.jpg", "img2.PNG", "img10.psd"],
        )

    def test_merge_psd_and_png_preserves_alpha_and_deletes_originals(self):
        psd_path = self.folder / "left.psd"
        png_path = self.folder / "right.png"
        _write_rgba_psd(psd_path, [(10, 20, 30, 0), (40, 50, 60, 128)], (2, 1))
        Image.new("RGB", (2, 2), (200, 100, 50)).save(png_path)

        self.tool.merge_image(
            str(self.folder),
            ["left.psd", "right.png"],
            "merged",
            b_OkOpen=False,
            b_DelOldFile=True,
            b_create_folder=True,
            b_add_date=False,
            b_add_index=False,
            format="png",
        )
        self.assertFalse(psd_path.exists())
        self.assertFalse(png_path.exists())
        out_path = self.folder / "New" / "merged.png"
        self.assertTrue(out_path.is_file())
        with Image.open(out_path) as out:
            self.assertEqual(out.mode, "RGBA")
            self.assertEqual(out.size, (6, 2))
            # Pillow 缩放 RGBA 时会按预乘 alpha 插值，断言缩放后仍保留全透明与半透明通道。
            self.assertEqual(out.getpixel((0, 0))[3], 0)
            self.assertTrue(0 < out.getpixel((3, 0))[3] < 255)
            self.assertEqual(out.getpixel((4, 0)), (200, 100, 50, 255))

        # 同高图合并时跳过重采样，完整保留全透明像素的原始 RGB 值。
        same_psd = self.folder / "same_a.psd"
        same_png = self.folder / "same_b.png"
        _write_rgba_psd(same_psd, [(10, 20, 30, 0)], (1, 1))
        Image.new("RGB", (1, 1), (90, 80, 70)).save(same_png)
        self.tool.merge_image(
            str(self.folder),
            ["same_a.psd", "same_b.png"],
            "same_height",
            b_OkOpen=False,
            b_DelOldFile=False,
            b_create_folder=False,
            b_add_date=False,
            b_add_index=False,
            format="png",
        )
        with Image.open(self.folder / "same_height.png") as out:
            self.assertEqual(out.mode, "RGBA")
            self.assertEqual(out.getpixel((0, 0)), (10, 20, 30, 0))
            self.assertEqual(out.getpixel((1, 0)), (90, 80, 70, 255))

    def test_merge_cmyk_gray_indexed_and_lab_psd_to_jpg_and_png(self):
        # 使用 8x8 色块避免 JPEG 4:2:0 色度子采样在 1px 相邻块之间串色。
        w, h = 8, 8
        n = w * h
        # PSD 的 CMYK 通道为反相值：C=0%(255), M=100%(0), Y=0%(255), K=0%(255) -> RGB (255, 0, 255)
        cmyk = self.folder / "cmyk.psd"
        cmyk.write_bytes(_build_psd(w, h, 4, 8, 4, [bytes([255]) * n, bytes([0]) * n, bytes([255]) * n, bytes([255]) * n]))
        gray = self.folder / "gray.psd"
        gray.write_bytes(_build_psd(w, h, 1, 8, 1, [bytes([120]) * n]))
        indexed = self.folder / "indexed.psd"
        _write_indexed_psd(indexed, bytes([0]) * n, (w, h), [(15, 200, 90)])
        lab = self.folder / "lab.psd"
        lab.write_bytes(_build_psd(w, h, 3, 8, 9, [bytes([128]) * n, bytes([128]) * n, bytes([128]) * n]))

        self.tool.merge_image(
            str(self.folder),
            ["cmyk.psd", "gray.psd", "indexed.psd", "lab.psd"],
            "mixed",
            b_OkOpen=False,
            b_DelOldFile=False,
            b_create_folder=False,
            b_add_date=False,
            b_add_index=False,
            format="JPG",
        )
        with Image.open(self.folder / "mixed.jpg") as out:
            self.assertEqual(out.mode, "RGB")
            self.assertEqual(out.size, (32, 8))
            r, g, b = out.getpixel((4, 4))
            self.assertTrue(r > 235 and g < 20 and b > 235, f"CMYK 转 RGB 异常: {(r, g, b)}")
            gray_px = out.getpixel((12, 4))
            self.assertTrue(all(abs(c - 120) < 15 for c in gray_px), f"灰度转换异常: {gray_px}")
            idx_px = out.getpixel((20, 4))
            self.assertTrue(all(abs(a - b) < 20 for a, b in zip(idx_px, (15, 200, 90))), f"索引色转换异常: {idx_px}")

        # 含 LAB 与 RGBA 混拼为 PNG 时，LAB 区域 Alpha 必须保持 255 而非 0。
        rgba = self.folder / "alpha.psd"
        _write_rgba_psd(rgba, [(1, 2, 3, 100)] * n, (w, h))
        self.tool.merge_image(
            str(self.folder),
            ["lab.psd", "alpha.psd"],
            "lab_alpha",
            b_OkOpen=False,
            b_DelOldFile=False,
            b_create_folder=False,
            b_add_date=False,
            b_add_index=False,
            format="png",
        )
        with Image.open(self.folder / "lab_alpha.png") as out:
            self.assertEqual(out.mode, "RGBA")
            self.assertEqual(out.getpixel((0, 0))[3], 255)
            self.assertEqual(out.getpixel((w, 0)), (1, 2, 3, 100))

    def test_merge_rejects_invalid_psd_without_deleting_sources(self):
        good = self.folder / "good.png"
        Image.new("RGB", (2, 2), (10, 20, 30)).save(good)
        psd16 = self.folder / "bit16.psd"
        psd16.write_bytes(_build_psd(2, 2, 3, 16, 3, [b"\x00" * 8] * 3))
        with self.assertRaisesRegex(ValueError, "16 位 PSD"):
            self.tool.merge_image(
                str(self.folder),
                ["good.png", "bit16.psd"],
                "should_fail",
                b_OkOpen=False,
                b_DelOldFile=True,
                b_create_folder=False,
                b_add_date=False,
                b_add_index=False,
                format="png",
            )
        self.assertTrue(good.exists())
        self.assertTrue(psd16.exists())
        self.assertFalse((self.folder / "should_fail.png").exists())

    def test_separator_rgb_psd_outputs_lossless_png_and_releases_handle(self):
        psd = self.folder / "layer.PSD"
        pixels = [(10, 20, 30, 40), (200, 150, 100, 255)]
        _write_rgba_psd(psd, pixels, (2, 1), compression=1)
        self.tool.separator_rgb(str(psd))
        psd.unlink()  # 若未释放句柄，Windows 上会抛 PermissionError。

        expected = {
            "R": [10, 200],
            "G": [20, 150],
            "B": [30, 100],
            "A": [40, 255],
        }
        for ch, vals in expected.items():
            out_path = self.folder / f"layer_{ch}.png"
            self.assertTrue(out_path.is_file())
            with Image.open(out_path) as out:
                self.assertEqual(out.format, "PNG")
                self.assertEqual(out.mode, "L")
                self.assertEqual(_read_pixels(out), vals)

    def test_separator_rgb_lab_and_disguised_psd_and_keeps_other_extensions(self):
        lab = self.folder / "color_lab.psd"
        lab.write_bytes(_build_psd(1, 1, 3, 8, 9, [bytes([128]), bytes([128]), bytes([128])]))
        self.tool.separator_rgb(str(lab))
        with Image.open(self.folder / "color_lab_A.png") as alpha:
            self.assertEqual(alpha.getpixel((0, 0)), 255)

        disguised = self.folder / "fake.jpg"
        _write_rgb_psd(disguised, [(11, 22, 33)], (1, 1))
        self.tool.separator_rgb(str(disguised))
        self.assertTrue((self.folder / "fake_R.png").is_file())
        self.assertFalse((self.folder / "fake_R.jpg").exists())

        for ext in (".png", ".jpg", ".tga"):
            with self.subTest(ext=ext):
                src = self.folder / f"sample{ext}"
                Image.new("RGB", (2, 2), (30, 60, 90)).save(src)
                self.tool.separator_rgb(str(src))
                for ch in ("R", "G", "B", "A"):
                    self.assertTrue((self.folder / f"sample_{ch}{ext}").is_file())

    def test_flip_green_psd_rgb_rgba_indexed_and_packbits(self):
        rgb_psd = self.folder / "normal_rgb.psd"
        _write_rgb_psd(rgb_psd, [(128, 64, 250), (0, 255, 10)], (2, 1), compression=0)
        original = rgb_psd.read_bytes()
        out_rgb = self.tool.flip_green(rgb_psd)
        self.assertEqual(rgb_psd.read_bytes(), original)
        with Image.open(out_rgb) as out:
            self.assertEqual(out.format, "PNG")
            self.assertEqual(_read_pixels(out), [(128, 191, 250), (0, 0, 10)])
        with Image.open(self.tool.flip_green(out_rgb)) as restored:
            self.assertEqual(_read_pixels(restored), [(128, 64, 250), (0, 255, 10)])

        rgba_psd = self.folder / "normal_rgba.psd"
        _write_rgba_psd(rgba_psd, [(10, 100, 200, 77), (20, 200, 50, 0)], (2, 1), compression=1)
        out_rgba = self.tool.flip_green(rgba_psd)
        rgba_psd.unlink()
        with Image.open(out_rgba) as out:
            self.assertEqual(out.format, "PNG")
            self.assertEqual(_read_pixels(out), [(10, 155, 200, 77), (20, 55, 50, 0)])

        indexed_psd = self.folder / "normal_indexed.psd"
        _write_indexed_psd(indexed_psd, bytes([0, 1]), (2, 1), [(12, 34, 56), (90, 200, 240)])
        out_idx = self.tool.flip_green(indexed_psd)
        with Image.open(out_idx) as out:
            self.assertEqual(out.format, "PNG")
            self.assertEqual(_read_pixels(out), [(12, 221, 56, 255), (90, 55, 240, 255)])

    def test_invalid_and_unsupported_psd_raise_clear_chinese_errors(self):
        cases = {
            "rgb16.psd": (_build_psd(2, 2, 3, 16, 3, [b"\x00" * 8] * 3), "16 位 PSD"),
            "gray16.psd": (_build_psd(2, 2, 1, 16, 1, [b"\x00" * 8]), "16 位 PSD"),
            "rgb32.psd": (_build_psd(1, 1, 3, 32, 3, [b"\x00" * 4] * 3), "32 位 PSD"),
            "doc.psb.psd": (_build_psd(1, 1, 3, 8, 3, [b"\x00"] * 3, version=2), "PSB"),
            "zip_no_compat.psd": (_build_psd(2, 2, 3, 8, 3, [], compression=2), "合成图像"),
            "missing_img.psd": (_build_psd(2, 2, 3, 8, 3, None), "合成图像"),
            "truncated.psd": (_build_psd(2, 2, 3, 8, 3, [b"\x01\x02"]), "合成图像"),
            "corrupt_magic.psd": (b"not a psd", "合成图像"),
            "short_header.psd": (b"8BPS\x00\x01\x00", "已损坏"),
            "few_channels.psd": (_build_psd(1, 1, 2, 8, 3, [b"\x00", b"\x00"]), "通道"),
            "zero_size.psd": (_build_psd(0, 2, 3, 8, 3, [b""] * 3), "已损坏"),
        }
        for filename, (payload, expected_msg) in cases.items():
            path = self.folder / filename
            path.write_bytes(payload)
            with self.subTest(func="flip_green", filename=filename):
                with self.assertRaisesRegex(ValueError, expected_msg):
                    self.tool.flip_green(path)
            with self.subTest(func="separator_rgb", filename=filename):
                with self.assertRaisesRegex(ValueError, expected_msg):
                    self.tool.separator_rgb(str(path))

        gray_psd = self.folder / "gray.psd"
        gray_psd.write_bytes(_build_psd(2, 2, 1, 8, 1, [b"\x80" * 4]))
        with self.assertRaisesRegex(ValueError, "灰度 PSD"):
            self.tool.flip_green(gray_psd)

        cmyk_psd = self.folder / "cmyk.psd"
        cmyk_psd.write_bytes(_build_psd(1, 1, 4, 8, 4, [b"\xff"] * 4))
        with self.assertRaisesRegex(ValueError, "CMYK"):
            self.tool.flip_green(cmyk_psd)

    def test_flip_green_batch_handles_psd_folder_and_isolates_errors(self):
        good = self.folder / "ok.psd"
        _write_rgb_psd(good, [(5, 100, 200)], (1, 1))
        bad16 = self.folder / "bad16.psd"
        bad16.write_bytes(_build_psd(1, 1, 3, 16, 3, [b"\x00\x00"] * 3))
        gray = self.folder / "gray.psd"
        gray.write_bytes(_build_psd(1, 1, 1, 8, 1, [b"\x50"]))
        zip_psd = self.folder / "nocompat.psd"
        zip_psd.write_bytes(_build_psd(2, 2, 3, 8, 3, [], compression=2))
        existing = self.folder / "ok_FlipG.png"
        existing.write_bytes(b"keep")

        count, errors = self.tool.flip_green_batch([self.folder])
        self.assertEqual(count, 1)
        self.assertEqual(len(errors), 3)
        joined = "\n".join(errors)
        self.assertIn("bad16.psd", joined)
        self.assertIn("gray.psd", joined)
        self.assertIn("nocompat.psd", joined)
        self.assertEqual(existing.read_bytes(), b"keep")
        with Image.open(self.folder / "ok_FlipG_01.png") as out:
            self.assertEqual(out.getpixel((0, 0)), (5, 155, 200))

        # 再次拖入同一文件夹（无后缀模式）时应跳过已有输出，仅再次处理 ok.psd。
        count2, errors2 = self.tool.flip_green_batch([self.folder], add_suffix=False)
        self.assertEqual(count2, 1)
        self.assertEqual(len(errors2), 3)
        self.assertTrue((self.folder / "ok.png").is_file())
        count3, errors3 = self.tool.flip_green_batch([self.folder], add_suffix=False)
        self.assertEqual(count3, 1)
        self.assertEqual(len(errors3), 3)
        self.assertTrue((self.folder / "ok_01.png").is_file())

    # ==================== 二次优化回归测试（P0-1 ~ P2-9） ====================

    def test_p0_1_merge_avoids_overwriting_and_deleting_output_matching_input(self):
        # 关闭新建文件夹、日期和序号且勾选删旧文件，输出名与输入同名（大小写不同）时必须递增且不删成品。
        a = self.folder / "Target.png"
        b = self.folder / "other.png"
        existing = self.folder / "target_01.png"
        Image.new("RGB", (2, 2), (255, 0, 0)).save(a)
        Image.new("RGB", (2, 2), (0, 255, 0)).save(b)
        existing.write_bytes(b"keep-existing")

        self.tool.merge_image(
            str(self.folder),
            ["Target.png", "other.png"],
            "target",
            b_OkOpen=False,
            b_DelOldFile=True,
            b_create_folder=False,
            b_add_date=False,
            b_add_index=False,
            format="png",
        )
        self.assertFalse(a.exists())
        self.assertFalse(b.exists())
        self.assertEqual(existing.read_bytes(), b"keep-existing")
        out_path = self.folder / "target_02.png"
        self.assertTrue(out_path.is_file())
        with Image.open(out_path) as out:
            self.assertEqual(out.size, (4, 2))
            self.assertEqual(out.getpixel((0, 0)), (255, 0, 0))
            self.assertEqual(out.getpixel((2, 0)), (0, 255, 0))

        # 不删旧文件时同样不得覆盖原输入文件。
        keep_a = self.folder / "same.png"
        keep_b = self.folder / "mate.png"
        Image.new("RGB", (1, 1), (10, 20, 30)).save(keep_a)
        Image.new("RGB", (1, 1), (40, 50, 60)).save(keep_b)
        orig_bytes = keep_a.read_bytes()
        self.tool.merge_image(
            str(self.folder),
            ["same.png", "mate.png"],
            "same",
            b_OkOpen=False,
            b_DelOldFile=False,
            b_create_folder=False,
            b_add_date=False,
            b_add_index=False,
            format="png",
        )
        self.assertEqual(keep_a.read_bytes(), orig_bytes)
        self.assertTrue((self.folder / "same_01.png").is_file())

        # 开启 b_add_index 且输入名恰好叫 out_01.png 时跳过并保留成品。
        idx_a = self.folder / "out_01.png"
        idx_b = self.folder / "extra.png"
        Image.new("RGB", (1, 1), (1, 2, 3)).save(idx_a)
        Image.new("RGB", (1, 1), (4, 5, 6)).save(idx_b)
        self.tool.merge_image(
            str(self.folder),
            ["out_01.png", "extra.png"],
            "out",
            b_OkOpen=False,
            b_DelOldFile=True,
            b_create_folder=False,
            b_add_date=False,
            b_add_index=True,
            format="png",
        )
        self.assertFalse(idx_a.exists())
        self.assertFalse(idx_b.exists())
        self.assertTrue((self.folder / "out_02.png").is_file())

    def test_p0_2_cross_directory_merge_preserves_full_paths_and_protects_unselected(self):
        dir_a = self.folder / "dirA"
        dir_b = self.folder / "dirB"
        dir_a.mkdir()
        dir_b.mkdir()

        sel_a = dir_a / "first.png"
        decoy_in_a = dir_a / "second.png"  # 同名但未选中！绝不能被读取或误删
        sel_b = dir_b / "second.png"
        Image.new("RGB", (2, 2), (255, 0, 0)).save(sel_a)
        Image.new("RGB", (2, 2), (0, 0, 255)).save(decoy_in_a)
        Image.new("RGB", (2, 2), (0, 255, 0)).save(sel_b)
        decoy_bytes = decoy_in_a.read_bytes()

        # 刻意让无关空目录排在 select_images[0] 之前，验证输出目录仍取首个选中文件所在目录。
        unrelated_dir = self.folder / "00_empty"
        unrelated_dir.mkdir()
        app = _make_headless_app(
            [str(unrelated_dir), str(sel_a), str(sel_b)],
            tab_index=0,
            name="cross",
            fmt="PNG",
            b_DelOldFile=1,
            b_create_folder=0,
            b_add_date=0,
            b_add_index=0,
        )
        with mock.patch("src.ImageMergeTool.messagebox.showerror") as mock_err:
            app.on_run()
            # 只有空目录触发图片不足提示
            self.assertEqual(mock_err.call_count, 1)

        out_path = dir_a / "cross.png"
        self.assertTrue(out_path.is_file())
        with Image.open(out_path) as out:
            self.assertEqual(out.size, (4, 2))
            self.assertEqual(out.getpixel((0, 0)), (255, 0, 0))
            self.assertEqual(out.getpixel((2, 0)), (0, 255, 0))
        self.assertFalse(sel_a.exists())
        self.assertFalse(sel_b.exists())
        self.assertTrue(decoy_in_a.is_file())
        self.assertEqual(decoy_in_a.read_bytes(), decoy_bytes)

        # 直接调用 core.merge_image 混传相对名与绝对路径时同样正确。
        rel_img = dir_a / "rel.png"
        abs_img = dir_b / "abs.png"
        Image.new("RGB", (1, 1), (11, 22, 33)).save(rel_img)
        Image.new("RGB", (1, 1), (44, 55, 66)).save(abs_img)
        self.tool.merge_image(
            str(dir_a),
            ["rel.png", str(abs_img)],
            "mixed_paths",
            b_OkOpen=False,
            b_DelOldFile=True,
            b_create_folder=False,
            b_add_date=False,
            b_add_index=False,
            format="png",
        )
        self.assertFalse(rel_img.exists())
        self.assertFalse(abs_img.exists())
        with Image.open(dir_a / "mixed_paths.png") as out:
            self.assertEqual(out.getpixel((0, 0)), (11, 22, 33))
            self.assertEqual(out.getpixel((1, 0)), (44, 55, 66))

    def test_p1_3_extra_channels_and_unsupported_modes_rejected_and_bitmap_supported(self):
        extra_channel_cases = {
            "rgb5_rle.psd": _build_psd(2, 2, 5, 8, 3, [b"\x10" * 4] * 5, compression=1),
            # 截断的 5 通道 RAW（仅含 3 通道数据），旧实现会被 Pillow 静默接受
            "rgb5_raw_trunc.psd": _build_psd(2, 2, 5, 8, 3, [b"\x10" * 4] * 3, compression=0),
            "cmyk5.psd": _build_psd(2, 2, 5, 8, 4, [b"\xff" * 4] * 5, compression=0),
            "gray2.psd": _build_psd(2, 2, 2, 8, 1, [b"\x80" * 4] * 2, compression=0),
            "indexed2.psd": _build_psd(2, 2, 2, 8, 2, [b"\x00" * 4] * 2, color_mode_data=b"\x00" * 768),
            "bitmap2.psd": _build_psd(8, 1, 2, 1, 0, [b"\xff", b"\x00"]),
            "lab4.psd": _build_psd(2, 2, 4, 8, 9, [b"\x80" * 4] * 4, compression=0),
        }
        for filename, payload in extra_channel_cases.items():
            path = self.folder / filename
            path.write_bytes(payload)
            with self.subTest(filename=filename):
                with self.assertRaisesRegex(ValueError, "额外通道/专色通道"):
                    self.tool.separator_rgb(str(path))

        unsupported_mode_cases = {
            "multichannel.psd": _build_psd(2, 2, 1, 8, 7, [b"\x80" * 4]),
            "duotone.psd": _build_psd(2, 2, 1, 8, 8, [b"\x80" * 4]),
            "bitmap8.psd": _build_psd(2, 2, 1, 8, 0, [b"\x80" * 4]),
        }
        for filename, payload in unsupported_mode_cases.items():
            path = self.folder / filename
            path.write_bytes(payload)
            with self.subTest(filename=filename):
                with self.assertRaisesRegex(ValueError, "位深或颜色模式"):
                    self.tool.separator_rgb(str(path))

        # 合法 1-bit 单通道 Bitmap PSD 正常支持分离与合并
        bmp_psd = self.folder / "bitmap1.psd"
        bmp_psd.write_bytes(_build_psd(8, 1, 1, 1, 0, [b"\x80"]))
        self.tool.separator_rgb(str(bmp_psd))
        with Image.open(self.folder / "bitmap1_R.png") as r_ch:
            self.assertEqual(r_ch.size, (8, 1))
        with Image.open(self.folder / "bitmap1_A.png") as a_ch:
            self.assertEqual(a_ch.getpixel((0, 0)), 255)

    def test_p1_4_psd_version_info_has_real_merged_data(self):
        # hasRealMergedData = 0（关闭最大化兼容）：虽然有占位像素，但必须拒绝。
        no_compat_res = _build_psd_resource(1057, struct.pack(">IB", 1, 0) + b"\x00" * 8)
        no_compat = self.folder / "no_max_compat.psd"
        _write_rgb_psd(no_compat, [(255, 255, 255)] * 4, (2, 2), resources=no_compat_res)

        ok_png = self.folder / "peer.png"
        Image.new("RGB", (2, 2), (10, 20, 30)).save(ok_png)

        with self.assertRaisesRegex(ValueError, "最大化兼容"):
            self.tool.separator_rgb(str(no_compat))
        with self.assertRaisesRegex(ValueError, "最大化兼容"):
            self.tool.flip_green(no_compat)
        with self.assertRaisesRegex(ValueError, "最大化兼容"):
            self.tool.merge_image(
                str(self.folder),
                ["peer.png", "no_max_compat.psd"],
                "fail_compat",
                b_OkOpen=False,
                b_DelOldFile=False,
                b_create_folder=False,
                b_add_date=False,
                b_add_index=False,
                format="png",
            )

        # hasRealMergedData = 1（开启最大化兼容）：正常放行。
        compat_res = _build_psd_resource(1057, struct.pack(">IB", 1, 1) + b"\x00" * 8)
        with_compat = self.folder / "with_max_compat.psd"
        _write_rgb_psd(with_compat, [(12, 34, 56)], (1, 1), resources=compat_res)
        out = self.tool.flip_green(with_compat)
        with Image.open(out) as im:
            self.assertEqual(im.getpixel((0, 0)), (12, 221, 56))

    def test_p1_5_separator_rgb_avoids_overwrite_and_cleans_up_on_error(self):
        art_png = self.folder / "art.png"
        art_psd = self.folder / "art.psd"
        Image.new("RGBA", (1, 1), (10, 20, 30, 40)).save(art_png)
        _write_rgba_psd(art_psd, [(110, 120, 130, 140)], (1, 1))

        # 无冲突时沿用原有命名 art_R.png .. art_A.png
        self.tool.separator_rgb(str(art_png))
        orig_outputs = {ch: (self.folder / f"art_{ch}.png").read_bytes() for ch in ("R", "G", "B", "A")}

        # 同目录再分离 art.psd 时，不覆盖已有 art_*.png，整组统一写入 art_01_*.png
        self.tool.separator_rgb(str(art_psd))
        for ch, raw in orig_outputs.items():
            self.assertEqual((self.folder / f"art_{ch}.png").read_bytes(), raw)
        expected = {"R": 110, "G": 120, "B": 130, "A": 140}
        for ch, val in expected.items():
            with Image.open(self.folder / f"art_01_{ch}.png") as out:
                self.assertEqual(out.getpixel((0, 0)), val)

        # 仅某一个通道存在冲突（如 art_02_B.png）时，整组跳过 _02 写入 _03
        conflict_b = self.folder / "art_02_B.png"
        conflict_b.write_bytes(b"keep-b")
        self.tool.separator_rgb(str(art_psd))
        self.assertEqual(conflict_b.read_bytes(), b"keep-b")
        self.assertFalse((self.folder / "art_02_R.png").exists())
        for ch in ("R", "G", "B", "A"):
            self.assertTrue((self.folder / f"art_03_{ch}.png").is_file())

        # 写入中途失败时必须清理本次已创建的半成品文件
        mid_psd = self.folder / "midfail.psd"
        _write_rgba_psd(mid_psd, [(1, 2, 3, 4)], (1, 1))
        real_save = Image.Image.save
        call_count = 0

        def flaky_save(im_self, fp, *args, **kwargs):
            nonlocal call_count
            call_count += 1
            if call_count == 3:
                raise OSError("disk full")
            return real_save(im_self, fp, *args, **kwargs)

        with mock.patch.object(Image.Image, "save", flaky_save):
            with self.assertRaisesRegex(OSError, "disk full"):
                self.tool.separator_rgb(str(mid_psd))
        for ch in ("R", "G", "B", "A"):
            self.assertFalse((self.folder / f"midfail_{ch}.png").exists())

        # 并发竞态遇到 FileExistsError 时，清理已写通道并顺延到下一序号组
        race_psd = self.folder / "race.psd"
        _write_rgba_psd(race_psd, [(7, 8, 9, 10)], (1, 1))
        real_open = open
        race_triggered = False

        def racing_open(file, mode="r", *args, **kwargs):
            nonlocal race_triggered
            if mode == "xb" and not race_triggered and str(file).endswith("race_G.png"):
                race_triggered = True
                raise FileExistsError("simulated concurrent creation")
            return real_open(file, mode, *args, **kwargs)

        with mock.patch("builtins.open", side_effect=racing_open):
            self.tool.separator_rgb(str(race_psd))
        self.assertFalse((self.folder / "race_R.png").exists())
        for ch in ("R", "G", "B", "A"):
            self.assertTrue((self.folder / f"race_01_{ch}.png").is_file())

    def test_p1_6_indexed_psd_transparency_index_1047_preserved(self):
        palette = [(10, 20, 30), (40, 100, 200), (90, 150, 210)]
        idx_psd = self.folder / "indexed_trans.psd"
        _write_indexed_psd(idx_psd, bytes([0, 1, 2]), (3, 1), palette, transparent_index=1)

        # 1) merge_image 到 PNG 保留透明像素
        peer = self.folder / "opaque.png"
        Image.new("RGB", (1, 1), (250, 240, 230)).save(peer)
        self.tool.merge_image(
            str(self.folder),
            ["indexed_trans.psd", "opaque.png"],
            "idx_merged",
            b_OkOpen=False,
            b_DelOldFile=False,
            b_create_folder=False,
            b_add_date=False,
            b_add_index=False,
            format="png",
        )
        with Image.open(self.folder / "idx_merged.png") as merged:
            self.assertEqual(merged.mode, "RGBA")
            self.assertEqual(merged.getpixel((0, 0)), (10, 20, 30, 255))
            self.assertEqual(merged.getpixel((1, 0)), (40, 100, 200, 0))
            self.assertEqual(merged.getpixel((2, 0)), (90, 150, 210, 255))
            self.assertEqual(merged.getpixel((3, 0)), (250, 240, 230, 255))

        # 2) separator_rgb 正确输出 A 通道（透明像素为 0，其余为 255）
        self.tool.separator_rgb(str(idx_psd))
        with Image.open(self.folder / "indexed_trans_A.png") as a_ch:
            self.assertEqual(_read_pixels(a_ch), [255, 0, 255])
        with Image.open(self.folder / "indexed_trans_G.png") as g_ch:
            self.assertEqual(_read_pixels(g_ch), [20, 100, 150])

        # 3) flip_green 反转 G 且保留透明索引对应的 Alpha=0
        flipped = self.tool.flip_green(idx_psd)
        with Image.open(flipped) as out:
            self.assertEqual(out.mode, "RGBA")
            self.assertEqual(
                _read_pixels(out),
                [(10, 235, 30, 255), (40, 155, 200, 0), (90, 105, 210, 255)],
            )

        # 4) 越界透明索引（如 0xFFFF）应被安全忽略，不崩溃也不误置透明
        oob_psd = self.folder / "indexed_oob.psd"
        _write_indexed_psd(oob_psd, bytes([0, 1]), (2, 1), palette, transparent_index=0xFFFF)
        self.tool.separator_rgb(str(oob_psd))
        with Image.open(self.folder / "indexed_oob_A.png") as a_ch:
            self.assertEqual(_read_pixels(a_ch), [255, 255])

    def test_p2_7_get_dir_images_path_supports_pillow_formats_while_flip_keeps_whitelist(self):
        for name in ("img1.jpg", "img2.PNG", "img3.bmp", "img4.tiff", "img5.webp", "img10.psd", "notes.txt", "readme.md"):
            (self.folder / name).write_bytes(b"placeholder")
        (self.folder / "subdir").mkdir()
        self.assertEqual(
            self.tool.get_dir_images_path(self.folder),
            ["img1.jpg", "img2.PNG", "img3.bmp", "img4.tiff", "img5.webp", "img10.psd"],
        )
        # FLIP_EXTENSIONS 仍严格保持 5 种法线贴图白名单
        self.assertEqual(set(FLIP_EXTENSIONS), {".png", ".jpg", ".jpeg", ".tga", ".psd"})
        flip_dir = self.folder / "flip_only"
        flip_dir.mkdir()
        Image.new("RGB", (2, 2), (10, 20, 30)).save(flip_dir / "a.png")
        Image.new("RGB", (2, 2), (10, 20, 30)).save(flip_dir / "b.bmp")
        count, errors = self.tool.flip_green_batch([flip_dir])
        self.assertEqual((count, errors), (1, []))
        self.assertTrue((flip_dir / "a_FlipG.png").is_file())
        self.assertFalse((flip_dir / "b_FlipG.png").exists())

    def test_p2_8_app_on_run_catches_dir_oserror_and_continues(self):
        bad_dir = self.folder / "unreadable"
        good_dir = self.folder / "readable"
        bad_dir.mkdir()
        good_dir.mkdir()
        Image.new("RGB", (2, 2), (10, 20, 30)).save(good_dir / "1.png")
        Image.new("RGB", (2, 2), (40, 50, 60)).save(good_dir / "2.png")

        real_get_dir = core.get_dir_images_path

        def failing_get_dir(self_core, path):
            if os.path.normcase(os.path.abspath(path)) == os.path.normcase(os.path.abspath(bad_dir)):
                raise PermissionError("access denied")
            return real_get_dir(self_core, path)

        # Tab 0：合并模式捕获不可读目录错误并继续处理剩余目录
        app_merge = _make_headless_app([str(bad_dir), str(good_dir)], tab_index=0, name="ok", fmt="PNG")
        with mock.patch.object(core, "get_dir_images_path", failing_get_dir):
            with mock.patch("src.ImageMergeTool.messagebox.showwarning") as mock_warn:
                app_merge.on_run()
                self.assertEqual(mock_warn.call_count, 1)
                self.assertIn("unreadable", mock_warn.call_args[0][1])
        self.assertTrue((good_dir / "ok.png").is_file())

        # Tab 1：分离模式捕获不可读目录错误并继续处理剩余目录
        sep_good = self.folder / "sep_good"
        sep_good.mkdir()
        Image.new("RGB", (2, 2), (70, 80, 90)).save(sep_good / "item.png")
        app_sep = _make_headless_app([str(bad_dir), str(sep_good)], tab_index=1)
        with mock.patch.object(core, "get_dir_images_path", failing_get_dir):
            with mock.patch("src.ImageMergeTool.messagebox.showwarning") as mock_warn:
                with mock.patch("src.ImageMergeTool.messagebox.showinfo"):
                    app_sep.on_run()
                self.assertEqual(mock_warn.call_count, 1)
                self.assertIn("unreadable", mock_warn.call_args[0][1])
        self.assertTrue((sep_good / "item_R.png").is_file())

    def test_p2_9_open_image_releases_mmap_lock_on_raw_gray_and_indexed_psd(self):
        gray_raw = self.folder / "gray_raw.psd"
        gray_raw.write_bytes(_build_psd(4, 4, 1, 8, 1, [b"\x77" * 16], compression=0))
        with _open_image(gray_raw) as im_gray:
            copied_gray = im_gray.copy()
        # 刻意保持 im_gray 引用存活，验证退出上下文后 Windows mmap 句柄已释放
        gray_raw.unlink()
        self.assertEqual(copied_gray.getpixel((0, 0)), 0x77)
        self.assertIsNotNone(im_gray)

        idx_raw = self.folder / "idx_raw.psd"
        _write_indexed_psd(idx_raw, bytes([0, 1, 0, 1]), (2, 2), [(12, 34, 56), (78, 90, 12)])
        with _open_image(idx_raw) as im_idx:
            copied_idx = im_idx.convert("RGB")
        idx_raw.unlink()
        self.assertEqual(copied_idx.getpixel((1, 0)), (78, 90, 12))
        self.assertIsNotNone(im_idx)

        # 端到端验证：merge_image 最后一个输入为 RAW 灰度 PSD 且勾选删旧文件时可正常删除
        first = self.folder / "first.png"
        last_gray = self.folder / "last_gray.psd"
        Image.new("RGB", (4, 4), (10, 20, 30)).save(first)
        last_gray.write_bytes(_build_psd(4, 4, 1, 8, 1, [b"\x60" * 16], compression=0))
        self.tool.merge_image(
            str(self.folder),
            ["first.png", "last_gray.psd"],
            "after_mmap",
            b_OkOpen=False,
            b_DelOldFile=True,
            b_create_folder=False,
            b_add_date=False,
            b_add_index=False,
            format="png",
        )
        self.assertFalse(first.exists())
        self.assertFalse(last_gray.exists())
        self.assertTrue((self.folder / "after_mmap.png").is_file())

    # ==================== 终审扩展回归测试（P0-1 / P0-2 / P1-1 / P1-2） ====================

    def test_final_p0_1_merge_alias_paths_samefile_and_dedup(self):
        # 1) \\?\ 扩展路径别名 + b_DelOldFile=True：不得覆盖并删除刚生成的成品
        dir_ext = self.folder / "ext_prefix"
        dir_ext.mkdir()
        target = dir_ext / "target.png"
        other = dir_ext / "other.png"
        Image.new("RGB", (2, 2), (255, 10, 20)).save(target)
        Image.new("RGB", (2, 2), (30, 40, 250)).save(other)

        ext_target = "\\\\?\\" + os.path.abspath(target)
        self.assertNotEqual(
            os.path.normcase(os.path.abspath(ext_target)),
            os.path.normcase(os.path.abspath(target)),
        )
        self.assertTrue(_is_same_file(ext_target, target))

        self.tool.merge_image(
            str(dir_ext),
            [ext_target, str(other)],
            "target",
            b_OkOpen=False,
            b_DelOldFile=True,
            b_create_folder=False,
            b_add_date=False,
            b_add_index=False,
            format="png",
        )
        self.assertFalse(target.exists())
        self.assertFalse(other.exists())
        out_ext = dir_ext / "target_01.png"
        self.assertTrue(out_ext.is_file())
        with Image.open(out_ext) as out:
            self.assertEqual(out.size, (4, 2))
            self.assertEqual(out.getpixel((0, 0)), (255, 10, 20))
            self.assertEqual(out.getpixel((2, 0)), (30, 40, 250))

        # 2) Windows 8.3 短文件名路径别名（如本卷禁用 8.3 则回退模拟 os.path.samefile）
        dir_short = self.folder / "short_alias"
        dir_short.mkdir()
        long_src = dir_short / "long output target.png"
        mate_src = dir_short / "mate image.png"
        Image.new("RGB", (2, 2), (11, 22, 33)).save(long_src)
        Image.new("RGB", (2, 2), (44, 55, 66)).save(mate_src)

        short_path = ""
        if os.name == "nt":
            buf = ctypes.create_unicode_buffer(1024)
            n = ctypes.windll.kernel32.GetShortPathNameW(str(long_src), buf, 1024)
            if n and buf.value and os.path.normcase(buf.value) != os.path.normcase(str(long_src)):
                short_path = buf.value

        if short_path:
            self.tool.merge_image(
                str(dir_short),
                [short_path, str(mate_src)],
                "long output target",
                b_OkOpen=False,
                b_DelOldFile=True,
                b_create_folder=False,
                b_add_date=False,
                b_add_index=False,
                format="png",
            )
            self.assertFalse(long_src.exists())
            self.assertFalse(mate_src.exists())
            out_short = dir_short / "long output target_01.png"
            self.assertTrue(out_short.is_file())
            with Image.open(out_short) as out:
                self.assertEqual(out.size, (4, 2))
                self.assertEqual(out.getpixel((0, 0)), (11, 22, 33))
                self.assertEqual(out.getpixel((2, 0)), (44, 55, 66))

        # 3) 模拟 os.path.samefile 二次防护：即便在删除阶段判定别名与成品为同一文件也绝不删除成品
        dir_mock = self.folder / "mock_samefile"
        dir_mock.mkdir()
        m1 = dir_mock / "one.png"
        m2 = dir_mock / "two.png"
        Image.new("RGB", (1, 1), (7, 8, 9)).save(m1)
        Image.new("RGB", (1, 1), (10, 11, 12)).save(m2)
        real_samefile = os.path.samefile

        def fake_samefile(p1, p2):
            names = {os.path.basename(os.fspath(p1)).lower(), os.path.basename(os.fspath(p2)).lower()}
            if names == {"one.png", "guarded.png"}:
                return True
            return real_samefile(p1, p2)

        with mock.patch("src.ImageMergeTool.os.path.samefile", side_effect=fake_samefile):
            self.tool.merge_image(
                str(dir_mock),
                [str(m1), str(m2)],
                "guarded",
                b_OkOpen=False,
                b_DelOldFile=True,
                b_create_folder=False,
                b_add_date=False,
                b_add_index=False,
                format="png",
            )
        # 首次候选 guarded.png 因 samefile 命中 one.png 而顺延到 guarded_01.png，成品完好留存
        self.assertTrue((dir_mock / "guarded_01.png").is_file())
        self.assertFalse(m1.exists())
        self.assertFalse(m2.exists())

        # 二次防线直测：即便选名阶段未命中、仅在删除阶段 samefile(src, save_path) 为 True，亦绝不删除成品
        m3 = dir_mock / "three.png"
        m4 = dir_mock / "four.png"
        Image.new("RGB", (1, 1), (13, 14, 15)).save(m3)
        Image.new("RGB", (1, 1), (16, 17, 18)).save(m4)

        def fake_samefile_on_delete(p1, p2):
            names = {os.path.basename(os.fspath(p1)).lower(), os.path.basename(os.fspath(p2)).lower()}
            if names == {"three.png", "guarded2.png"} and (dir_mock / "guarded2.png").exists():
                return True
            return real_samefile(p1, p2)

        with mock.patch("src.ImageMergeTool.os.path.samefile", side_effect=fake_samefile_on_delete):
            self.tool.merge_image(
                str(dir_mock),
                [str(m3), str(m4)],
                "guarded2",
                b_OkOpen=False,
                b_DelOldFile=True,
                b_create_folder=False,
                b_add_date=False,
                b_add_index=False,
                format="png",
            )
        self.assertTrue((dir_mock / "guarded2.png").is_file())
        self.assertTrue(m3.is_file())
        self.assertFalse(m4.exists())

        # 4) 同一文件通过普通路径与 \\?\ 别名重复传入时，删旧前按文件身份去重，不抛 FileNotFoundError
        dir_dup = self.folder / "dup_alias"
        dir_dup.mkdir()
        d1 = dir_dup / "dup.png"
        d2 = dir_dup / "peer.png"
        Image.new("RGB", (1, 1), (1, 2, 3)).save(d1)
        Image.new("RGB", (1, 1), (4, 5, 6)).save(d2)
        ext_d1 = "\\\\?\\" + os.path.abspath(d1)
        self.tool.merge_image(
            str(dir_dup),
            [str(d1), ext_d1, str(d2)],
            "merged_dup",
            b_OkOpen=False,
            b_DelOldFile=True,
            b_create_folder=False,
            b_add_date=False,
            b_add_index=False,
            format="png",
        )
        self.assertFalse(d1.exists())
        self.assertFalse(d2.exists())
        with Image.open(dir_dup / "merged_dup.png") as out:
            self.assertEqual(out.size, (3, 1))

    def test_final_p0_2_merge_protects_unselected_existing_and_exclusive_create(self):
        # 1) 跨目录 A/a.png + B/out.png，输出名 out 且关闭 b_add_index：
        #    未选中的 A/out.png 与 A/out.jpg 必须逐字节保留，成品顺延为 A/out_01.png / A/out_01.jpg
        for fmt in ("png", "jpg"):
            with self.subTest(format=fmt):
                dir_a = self.folder / f"dirA_{fmt}"
                dir_b = self.folder / f"dirB_{fmt}"
                dir_a.mkdir()
                dir_b.mkdir()

                sel_a = dir_a / "a.png"
                sel_b = dir_b / "out.png"
                unselected = dir_a / f"out.{fmt}"
                Image.new("RGB", (4, 4), (255, 0, 0)).save(sel_a)
                Image.new("RGB", (4, 4), (0, 255, 0)).save(sel_b)
                unselected.write_bytes(b"UNSELECTED_DO_NOT_OVERWRITE_" + fmt.encode("ascii"))
                expected_bytes = unselected.read_bytes()

                self.tool.merge_image(
                    str(dir_a),
                    [str(sel_a), str(sel_b)],
                    "out",
                    b_OkOpen=False,
                    b_DelOldFile=True,
                    b_create_folder=False,
                    b_add_date=False,
                    b_add_index=False,
                    format=fmt,
                )
                self.assertTrue(unselected.is_file())
                self.assertEqual(unselected.read_bytes(), expected_bytes)
                self.assertFalse(sel_a.exists())
                self.assertFalse(sel_b.exists())
                out_path = dir_a / f"out_01.{fmt}"
                self.assertTrue(out_path.is_file())
                with Image.open(out_path) as out:
                    self.assertEqual(out.size, (8, 4))

        # 2) 竞态触发 FileExistsError 时自动顺延编号
        dir_race = self.folder / "merge_race"
        dir_race.mkdir()
        r1 = dir_race / "r1.png"
        r2 = dir_race / "r2.png"
        Image.new("RGB", (1, 1), (10, 20, 30)).save(r1)
        Image.new("RGB", (1, 1), (40, 50, 60)).save(r2)
        real_open = open
        triggered = False

        def racing_open(file, mode="r", *args, **kwargs):
            nonlocal triggered
            if mode == "xb" and not triggered and str(file).endswith("race.png"):
                triggered = True
                raise FileExistsError("simulated race")
            return real_open(file, mode, *args, **kwargs)

        with mock.patch("builtins.open", side_effect=racing_open):
            self.tool.merge_image(
                str(dir_race),
                [str(r1), str(r2)],
                "race",
                b_OkOpen=False,
                b_DelOldFile=False,
                b_create_folder=False,
                b_add_date=False,
                b_add_index=False,
                format="png",
            )
        self.assertFalse((dir_race / "race.png").exists())
        self.assertTrue((dir_race / "race_01.png").is_file())

        # 3) 保存中途失败时必须清理新建的半成品，且不删除源文件
        dir_fail = self.folder / "merge_midfail"
        dir_fail.mkdir()
        f1 = dir_fail / "f1.png"
        f2 = dir_fail / "f2.png"
        Image.new("RGB", (1, 1), (10, 20, 30)).save(f1)
        Image.new("RGB", (1, 1), (40, 50, 60)).save(f2)
        with mock.patch.object(Image.Image, "save", side_effect=OSError("disk full")):
            with self.assertRaisesRegex(OSError, "disk full"):
                self.tool.merge_image(
                    str(dir_fail),
                    [str(f1), str(f2)],
                    "partial",
                    b_OkOpen=False,
                    b_DelOldFile=True,
                    b_create_folder=False,
                    b_add_date=False,
                    b_add_index=False,
                    format="png",
                )
        self.assertFalse((dir_fail / "partial.png").exists())
        self.assertTrue(f1.is_file())
        self.assertTrue(f2.is_file())

    def test_final_p1_1_indexed_psd_palette_integrity_validation(self):
        # 声明 768 字节调色板但文件在调色板中间截断
        header_idx = struct.pack(">4sH6sHIIHH", b"8BPS", 1, b"\x00" * 6, 1, 2, 2, 8, 2)
        trunc_declared_768 = header_idx + struct.pack(">I", 768) + (b"\x11" * 200)
        eof_after_header = header_idx

        bad_indexed_cases = {
            "idx_missing_palette.psd": _build_psd(2, 2, 1, 8, 2, [b"\x00" * 4], color_mode_data=b""),
            "idx_short_palette_300.psd": _build_psd(2, 2, 1, 8, 2, [b"\x00" * 4], color_mode_data=b"\x00" * 300),
            "idx_trunc_palette_768.psd": trunc_declared_768,
            "idx_eof_palette.psd": eof_after_header,
        }
        peer = self.folder / "peer_ok.png"
        Image.new("RGB", (2, 2), (100, 150, 200)).save(peer)
        peer_bytes = peer.read_bytes()

        for filename, payload in bad_indexed_cases.items():
            bad_psd = self.folder / filename
            bad_psd.write_bytes(payload)
            with self.subTest(filename=filename):
                with self.assertRaisesRegex(ValueError, "调色板数据缺失或损坏"):
                    self.tool.merge_image(
                        str(self.folder),
                        [peer.name, bad_psd.name],
                        f"out_{bad_psd.stem}",
                        b_OkOpen=False,
                        b_DelOldFile=True,
                        b_create_folder=False,
                        b_add_date=False,
                        b_add_index=False,
                        format="png",
                    )
                with self.assertRaisesRegex(ValueError, "调色板数据缺失或损坏"):
                    self.tool.separator_rgb(str(bad_psd))
                with self.assertRaisesRegex(ValueError, "调色板数据缺失或损坏"):
                    self.tool.flip_green(bad_psd)
                # 全部被拒绝且源文件与配对图完好无损、无半成品输出
                self.assertEqual(bad_psd.read_bytes(), payload)
                self.assertEqual(peer.read_bytes(), peer_bytes)
                self.assertFalse((self.folder / f"out_{bad_psd.stem}.png").exists())

        # 非索引色（RGB）头部 Color Mode Data 段长度声明越界时也必须拒绝
        header_rgb = struct.pack(">4sH6sHIIHH", b"8BPS", 1, b"\x00" * 6, 3, 2, 2, 8, 3)
        rgb_oob_color_sec = self.folder / "rgb_oob_color.psd"
        rgb_oob_color_sec.write_bytes(header_rgb + struct.pack(">I", 4096) + b"\x00" * 16)
        with self.assertRaisesRegex(ValueError, "已损坏"):
            self.tool.separator_rgb(str(rgb_oob_color_sec))

    def test_final_p1_2_psd_rle_row_length_and_compression_validation(self):
        valid_row = _packbits_literal(b"\x10\x20")  # 长度 3 字节

        # 1) 全零行长度表（RGB 2x2 共 6 行）
        rle_all_zero = struct.pack(">H", 1) + struct.pack(">6H", 0, 0, 0, 0, 0, 0) + (valid_row * 6)
        # 2) 单行长度为 0，其余行合法
        rle_one_zero = struct.pack(">H", 1) + struct.pack(">6H", 3, 3, 0, 3, 3, 3) + (valid_row * 6)
        # 3) 单行长度为 1（PackBits 编码任意 width>=1 的行至少需 2 字节）
        rle_len_one = struct.pack(">H", 1) + struct.pack(">6H", 3, 1, 3, 3, 3, 3) + (valid_row * 6)
        # 4) 所有行长度均 >= 2，但总和（6*3=18）超过剩余压缩字节数（仅 10 字节）
        rle_sum_overflow = struct.pack(">H", 1) + struct.pack(">6H", 3, 3, 3, 3, 3, 3) + (b"\x00\xaa" * 5)
        # 5) 行长度表本身截断（6 行需 12 字节，仅 6 字节）
        rle_trunc_table = struct.pack(">H", 1) + struct.pack(">3H", 3, 3, 3)

        bad_rle_cases = {
            "rle_all_zero.psd": _build_psd(2, 2, 3, 8, 3, None, raw_image_data=rle_all_zero),
            "rle_one_zero.psd": _build_psd(2, 2, 3, 8, 3, None, raw_image_data=rle_one_zero),
            "rle_len_one.psd": _build_psd(2, 2, 3, 8, 3, None, raw_image_data=rle_len_one),
            "rle_sum_overflow.psd": _build_psd(2, 2, 3, 8, 3, None, raw_image_data=rle_sum_overflow),
            "rle_trunc_table.psd": _build_psd(2, 2, 3, 8, 3, None, raw_image_data=rle_trunc_table),
        }
        peer = self.folder / "rle_peer.png"
        Image.new("RGB", (2, 2), (20, 40, 60)).save(peer)
        peer_bytes = peer.read_bytes()

        for filename, payload in bad_rle_cases.items():
            bad_psd = self.folder / filename
            bad_psd.write_bytes(payload)
            with self.subTest(filename=filename):
                with self.assertRaisesRegex(ValueError, "图像压缩数据损坏或不完整"):
                    self.tool.merge_image(
                        str(self.folder),
                        [peer.name, bad_psd.name],
                        f"out_{bad_psd.stem}",
                        b_OkOpen=False,
                        b_DelOldFile=True,
                        b_create_folder=False,
                        b_add_date=False,
                        b_add_index=False,
                        format="png",
                    )
                with self.assertRaisesRegex(ValueError, "图像压缩数据损坏或不完整"):
                    self.tool.separator_rgb(str(bad_psd))
                with self.assertRaisesRegex(ValueError, "图像压缩数据损坏或不完整"):
                    self.tool.flip_green(bad_psd)
                self.assertEqual(bad_psd.read_bytes(), payload)
                self.assertEqual(peer.read_bytes(), peer_bytes)
                self.assertFalse((self.folder / f"out_{bad_psd.stem}.png").exists())

        # ZIP 压缩（2 / 3）与未知压缩方式明确报错
        for comp, pattern in ((2, "暂不支持 ZIP 压缩的 PSD"), (3, "暂不支持 ZIP 压缩的 PSD"), (4, "压缩方式")):
            comp_psd = self.folder / f"comp_{comp}.psd"
            comp_psd.write_bytes(_build_psd(2, 2, 3, 8, 3, None, raw_image_data=struct.pack(">H", comp) + b"\x00" * 16))
            with self.subTest(compression=comp):
                with self.assertRaisesRegex(ValueError, pattern):
                    self.tool.separator_rgb(str(comp_psd))

        # 正例边界：width == 1 的合法 PackBits（每行恰 2 字节：1 控制字节 + 1 像素字节）与 1-bit Bitmap RLE 不得误杀
        rgb_1x2_rle = self.folder / "rgb_1x2_rle.psd"
        _write_rgb_psd(rgb_1x2_rle, [(12, 34, 56), (78, 90, 123)], (1, 2), compression=1)
        out_flip = self.tool.flip_green(rgb_1x2_rle)
        with Image.open(out_flip) as out:
            self.assertEqual(_read_pixels(out), [(12, 221, 56), (78, 165, 123)])

        bmp_row = _packbits_literal(b"\x80")  # 长度 2 字节
        bmp_rle_data = struct.pack(">H", 1) + struct.pack(">2H", len(bmp_row), len(bmp_row)) + (bmp_row * 2)
        bmp_rle = self.folder / "bitmap_1x2_rle.psd"
        bmp_rle.write_bytes(_build_psd(1, 2, 1, 1, 0, None, raw_image_data=bmp_rle_data))
        self.tool.separator_rgb(str(bmp_rle))
        self.assertTrue((self.folder / "bitmap_1x2_rle_R.png").is_file())

    def test_final_p1_2_packbits_row_boundary_mismatch_rejected(self):
        # 构造 2x3 8-bit RGB RLE PSD，每行真实编码 3 字节（总长 27 字节）；
        # 仅篡改行长度表为 [2,2,2,4,4,4,3,3,3]（每项 >= 2 且总和仍为 27），必须被三功能全部拒绝并保住原图。
        rows = [
            _packbits_literal(bytes([1, 2])),
            _packbits_literal(bytes([3, 4])),
            _packbits_literal(bytes([5, 6])),
            _packbits_literal(bytes([11, 12])),
            _packbits_literal(bytes([13, 14])),
            _packbits_literal(bytes([15, 16])),
            _packbits_literal(bytes([21, 22])),
            _packbits_literal(bytes([23, 24])),
            _packbits_literal(bytes([25, 26])),
        ]
        compressed_payload = b"".join(rows)

        # 对照：正确行长度表 [3]*9 正常解码
        good_raw = struct.pack(">H", 1) + struct.pack(">9H", *([3] * 9)) + compressed_payload
        good_psd = self.folder / "rle_2x3_good.psd"
        good_psd.write_bytes(_build_psd(2, 3, 3, 8, 3, None, raw_image_data=good_raw))
        out_good = self.tool.flip_green(good_psd)
        with Image.open(out_good) as img:
            self.assertEqual(
                _read_pixels(img),
                [
                    (1, 244, 21),
                    (2, 243, 22),
                    (3, 242, 23),
                    (4, 241, 24),
                    (5, 240, 25),
                    (6, 239, 26),
                ],
            )

        # 反例 1：行长度错配 [2,2,2,4,4,4,3,3,3]
        mismatch_raw = struct.pack(">H", 1) + struct.pack(">9H", 2, 2, 2, 4, 4, 4, 3, 3, 3) + compressed_payload
        # 反例 2：每行长度合法但单行解码字节数不足（宽 2 却只解码 1 字节）
        underflow_row = _packbits_literal(b"\x10")  # 解码 1 字节
        underflow_raw = struct.pack(">H", 1) + struct.pack(">9H", *([len(underflow_row)] * 9)) + (underflow_row * 9)
        # 反例 3：PackBits 重复段越过行宽（宽 2 却重复 3 字节：header=254 -> 257-254=3）
        overflow_row = bytes([254, 0x20])  # 长度 2，解码 3 字节 > width=2
        overflow_raw = struct.pack(">H", 1) + struct.pack(">9H", *([2] * 9)) + (overflow_row * 9)

        peer = self.folder / "rle_boundary_peer.png"
        Image.new("RGB", (2, 3), (9, 8, 7)).save(peer)
        peer_bytes = peer.read_bytes()

        for name, raw in (
            ("rle_row_mismatch.psd", mismatch_raw),
            ("rle_row_underflow.psd", underflow_raw),
            ("rle_row_overflow.psd", overflow_raw),
        ):
            bad_psd = self.folder / name
            payload = _build_psd(2, 3, 3, 8, 3, None, raw_image_data=raw)
            bad_psd.write_bytes(payload)
            with self.subTest(case=name):
                with self.assertRaisesRegex(ValueError, "图像压缩数据损坏或不完整"):
                    self.tool.merge_image(
                        str(self.folder),
                        [peer.name, bad_psd.name],
                        f"merged_{bad_psd.stem}",
                        b_OkOpen=False,
                        b_DelOldFile=True,
                        b_create_folder=False,
                        b_add_date=False,
                        b_add_index=False,
                        format="png",
                    )
                with self.assertRaisesRegex(ValueError, "图像压缩数据损坏或不完整"):
                    self.tool.separator_rgb(str(bad_psd))
                with self.assertRaisesRegex(ValueError, "图像压缩数据损坏或不完整"):
                    self.tool.flip_green(bad_psd)
                self.assertEqual(bad_psd.read_bytes(), payload)
                self.assertEqual(peer.read_bytes(), peer_bytes)
                self.assertFalse((self.folder / f"merged_{bad_psd.stem}.png").exists())

        # 正例：包含 PackBits 重复段（255 -> 重复 2 次）与 NOP（128）的合法 RLE 正常通过
        repeat_nop_rows = [
            bytes([128, 255, 10]),  # NOP + repeat 2x 10 (R)
            bytes([255, 20]),       # repeat 2x 20 (G)
            bytes([255, 30, 128]),  # repeat 2x 30 + NOP (B)
        ]
        valid_repeat_raw = (
            struct.pack(">H", 1)
            + struct.pack(">3H", *(len(r) for r in repeat_nop_rows))
            + b"".join(repeat_nop_rows)
        )
        valid_repeat_psd = self.folder / "rle_repeat_nop.psd"
        valid_repeat_psd.write_bytes(_build_psd(2, 1, 3, 8, 3, None, raw_image_data=valid_repeat_raw))
        out_repeat = self.tool.flip_green(valid_repeat_psd)
        with Image.open(out_repeat) as img:
            self.assertEqual(_read_pixels(img), [(10, 235, 30), (10, 235, 30)])


if __name__ == "__main__":
    unittest.main()
