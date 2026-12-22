import tempfile
import unittest
from pathlib import Path

from PIL import Image

from src.ImageMergeTool import core


class FlipGreenTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.tool = core()

    def test_all_green_values_and_transparent_pixels(self):
        path = self.folder / "法线.png"
        pixels = [(g // 2, g, 231, 255 - g) for g in range(256)]
        image = Image.new("RGBA", (16, 16))
        image.putdata(pixels)
        image.save(path)
        original = path.read_bytes()

        output = self.tool.flip_green(path)
        self.assertEqual(output.name, "法线_FlipG.png")
        self.assertEqual(path.read_bytes(), original)
        with Image.open(output) as result:
            self.assertEqual(result.size, image.size)
            self.assertEqual(list(result.getdata()), [(r, 255 - g, b, a) for r, g, b, a in pixels])
        with Image.open(self.tool.flip_green(output)) as restored:
            self.assertEqual(list(restored.getdata()), pixels)

    def test_rgb_inputs_use_lossless_output(self):
        for ext in ("png", "JPG", "jpeg", "tga"):
            with self.subTest(ext=ext):
                path = self.folder / f"normal.{ext}"
                Image.new("RGB", (2, 3), (128, 127, 250)).save(path)
                with Image.open(path) as source:
                    r, g, b = source.getpixel((0, 0))
                with Image.open(self.tool.flip_green(path)) as result:
                    self.assertEqual(result.format, "PNG")
                    self.assertEqual(result.getpixel((0, 0)), (r, 255 - g, b))

    def test_folder_skips_outputs_and_continues_after_bad_file(self):
        source = self.folder / "normal.png"
        Image.new("RGB", (1, 1), (0, 255, 127)).save(source)
        (self.folder / "bad.png").write_bytes(b"invalid")
        (self.folder / "notes.txt").touch()
        (self.folder / "subfolder").mkdir()
        existing = self.folder / "normal_FlipG.png"
        existing.write_bytes(b"keep")
        count, errors = self.tool.flip_green_batch([self.folder, source])
        self.assertEqual(count, 1)
        self.assertEqual(len(errors), 1)
        self.assertIn("bad.png", errors[0])
        self.assertEqual(existing.read_bytes(), b"keep")
        self.assertTrue((self.folder / "normal_FlipG_01.png").is_file())

    def test_suffix_and_folder_are_independent(self):
        source = self.folder / "Stone.png"
        Image.new("RGBA", (1, 1), (90, 127, 220, 40)).save(source)
        original = source.read_bytes()
        cases = [
            (True, False, "Stone_FlipG.png"),
            (False, False, "Stone_01.png"),
            (False, True, "FlipG/Stone.png"),
            (True, True, "FlipG/Stone_FlipG.png"),
        ]
        for suffix, folder, name in cases:
            with self.subTest(suffix=suffix, folder=folder):
                result = self.tool.flip_green_batch([source], add_suffix=suffix, create_folder=folder)
                self.assertEqual(result, (1, []))
                with Image.open(self.folder / name) as output:
                    self.assertEqual(output.getpixel((0, 0)), (90, 128, 220, 40))
                self.assertEqual(source.read_bytes(), original)

    def test_repeated_folder_drop_without_suffix(self):
        source = self.folder / "Stone.tga"
        Image.new("RGB", (1, 1), (90, 25, 220)).save(source)
        for _ in range(2):
            self.assertEqual(self.tool.flip_green_batch([self.folder], add_suffix=False), (1, []))
        self.assertTrue((self.folder / "Stone_01.png").exists())
        # 明确选择已生成的图片时，仍可反转回去。
        self.assertEqual(self.tool.flip_green_batch([self.folder / "Stone.png"], False, True), (1, []))
        with Image.open(self.folder / "FlipG/Stone.png") as restored:
            self.assertEqual(restored.getpixel((0, 0)), (90, 25, 220))

    def test_subfolders_are_local_to_each_input_and_preserve_existing_files(self):
        sources = []
        for directory in ("A", "B"):
            source = self.folder / directory / "Normal.png"
            source.parent.mkdir()
            Image.new("RGB", (1, 1), (5, 10, 15)).save(source)
            sources.append(source)
        existing = self.folder / "A/FlipG/Normal.png"
        existing.parent.mkdir()
        existing.write_bytes(b"keep")
        self.assertEqual(self.tool.flip_green_batch(sources, add_suffix=False, create_folder=True), (2, []))
        self.assertEqual(existing.read_bytes(), b"keep")
        self.assertTrue((self.folder / "A/FlipG/Normal_01.png").exists())
        self.assertTrue((self.folder / "B/FlipG/Normal.png").exists())
