from tkinter import ttk
from tkinter import filedialog, messagebox
import tkinter as tk
import webbrowser as web
import time
import sys
import os
import re
import json
import struct
from contextlib import contextmanager
from pathlib import Path

import PIL.Image as Image
from PIL.PngImagePlugin import PngInfo
import windnd  # pip install windnd

import ctypes
from ctypes.wintypes import MAX_PATH


SUPPORTED_EXTENSIONS = (".png", ".jpg", ".jpeg", ".tga", ".psd")
FLIP_EXTENSIONS = SUPPORTED_EXTENSIONS

_PSD_SIGNATURE = b"8BPS"
_PSD_HEADER_STRUCT = struct.Struct(">4sH6sHIIHH")
_PSD_UINT32_STRUCT = struct.Struct(">I")
_PSD_UINT16_STRUCT = struct.Struct(">H")
# (color_mode, depth) -> Pillow 可可靠解码的精确通道数集合
# 含额外 Alpha/专色通道时 Pillow RLE/RAW 解码会错位或静默截断，故严格限制。
_PSD_ALLOWED_CHANNELS = {
    (0, 1): (1,),    # Bitmap (1-bit)
    (1, 8): (1,),    # Grayscale (8-bit)
    (2, 8): (1,),    # Indexed (8-bit)
    (3, 8): (3, 4),  # RGB / RGBA (8-bit)
    (4, 8): (4,),    # CMYK (8-bit)
    (9, 8): (3,),    # Lab (8-bit)
}


# ==================== Config (JSON) ====================
class Config:
    def __init__(self, title="", bIsCustomPath=0, dirpath="./"):
        self.title = title
        self.flag = bIsCustomPath
        self.dirpath = dirpath

        # 配置文件路径，如: ./ImageMergeTool.json
        if bIsCustomPath:
            filename = f"{title}.json" if title else "config.json"
            self._filepath = os.path.join(dirpath, filename)
        else:
            self._filepath = self.make_conf_dir(title)

        self._data = {}
        self._read()

    def make_conf_dir(self, name="") -> str:
        # 获取我的文档路径，并创建目录
        directory_name = "LS_Toolkit"
        dll = ctypes.windll.shell32
        buf = ctypes.create_unicode_buffer(MAX_PATH + 1)
        if dll.SHGetSpecialFolderPathW(None, buf, 0x0005, False):
            print(buf.value)
            try:
                os.mkdir(f"{buf.value}\\{directory_name}")
            except Exception as e:
                print(e)
        else:
            print("Failure!")
        flie_path = f"{buf.value}\\{directory_name}\\{name}.json"
        return flie_path

    def get_filepath(self):
        return self._filepath

    def _read(self):
        """从磁盘读取整个 json"""
        if os.path.exists(self._filepath):
            try:
                with open(self._filepath, "r", encoding="utf-8") as f:
                    self._data = json.load(f)
            except (json.JSONDecodeError, OSError):
                self._data = {}
        else:
            self._data = {}

    def _write(self):
        """把内存数据写入磁盘"""
        try:
            with open(self._filepath, "w", encoding="utf-8") as f:
                json.dump(self._data, f, ensure_ascii=False, indent=4)
        except OSError as e:
            print(f"[Config] 写入失败: {e}")

    def load(self, section, key, default=None):
        """读取配置。兼容: cf.load("base", "name", "New")"""
        return self._data.get(section, {}).get(key, default)

    def save(self, section, key, value):
        """保存配置并立即写入磁盘。兼容: cf.save("base", "name", "New")"""
        if section not in self._data:
            self._data[section] = {}
        self._data[section][key] = value
        self._write()


# ==================== 工具函数 ====================
def _natural_key(s):
    """自然排序 key: New1, New2, New10 而不是 New1, New10, New2"""
    return [int(t) if t.isdigit() else t.lower() for t in re.split(r"(\d+)", s)]


def _flip_output_path(path, add_suffix, create_folder):
    folder = path.parent / "FlipG" if create_folder else path.parent
    suffix = "_FlipG" if add_suffix else ""
    return folder / f"{path.stem}{suffix}.png"


def _has_transparency(img) -> bool:
    return img.mode in ("RGBA", "LA", "PA") or "transparency" in img.info


def _readable_image_extensions() -> set[str]:
    """返回 Pillow 已注册的可读图片扩展名集合（并集 SUPPORTED_EXTENSIONS）。"""
    Image.init()
    exts = {ext.lower() for ext, fmt in Image.registered_extensions().items() if fmt in Image.OPEN}
    exts.update(SUPPORTED_EXTENSIONS)
    return exts


def _get_psd_resource(img, target_id: int) -> bytes | None:
    """从 Pillow PsdImageFile.resources 中提取指定 Image Resource ID 的原始数据。"""
    resources = getattr(img, "resources", None)
    if not resources:
        return None
    if isinstance(resources, dict):
        return resources.get(target_id)
    for item in resources:
        if isinstance(item, tuple) and len(item) >= 3 and item[0] == target_id:
            return item[2]
    return None


def _is_same_file(p1, p2) -> bool:
    """判断两个路径是否指向同一文件，优先按底层文件身份比对以兼容短文件名与 \\\\?\\ 前缀。"""
    try:
        return os.path.samefile(p1, p2)
    except OSError:
        return os.path.normcase(os.path.abspath(os.fspath(p1))) == os.path.normcase(os.path.abspath(os.fspath(p2)))


def _skip_psd_section(f, file_size: int, error_msg: str) -> int:
    """读取 PSD 4 字节大端变长段长度并跳过该段，若越界则抛出指定 ValueError。"""
    raw_len = f.read(_PSD_UINT32_STRUCT.size)
    if len(raw_len) < _PSD_UINT32_STRUCT.size:
        raise ValueError(error_msg)
    (sec_len,) = _PSD_UINT32_STRUCT.unpack(raw_len)
    if sec_len > file_size - f.tell():
        raise ValueError(error_msg)
    f.seek(sec_len, os.SEEK_CUR)
    return sec_len


def _validate_packbits_row(row_data: bytes, expected_len: int) -> bool:
    """校验单行 PackBits 压缩数据在声明边界内完整且准确解码为 expected_len 字节。"""
    pos = 0
    end = len(row_data)
    decoded = 0
    while pos < end:
        header = row_data[pos]
        pos += 1
        if header == 128:
            continue
        if header < 128:
            count = header + 1
            if pos + count > end:
                return False
            pos += count
            decoded += count
        else:
            if pos >= end:
                return False
            pos += 1
            decoded += 257 - header
        if decoded > expected_len:
            return False
    return decoded == expected_len


def _inspect_psd_header(path: Path) -> bool:
    """检查文件是否为 PSD，并在打开前校验文件头、调色板、变长段与 Image Data 完整性。"""
    with path.open("rb") as f:
        header = f.read(_PSD_HEADER_STRUCT.size)
        if not header.startswith(_PSD_SIGNATURE):
            return False
        if len(header) < _PSD_HEADER_STRUCT.size:
            raise ValueError("PSD 文件已损坏或缺少有效像素")

        _, version, _, channels, height, width, depth, color_mode = _PSD_HEADER_STRUCT.unpack(header)
        if version != 1:
            if version == 2:
                raise ValueError("暂不支持 PSB 大文档格式，请先另存为 8 位 PSD")
            raise ValueError(f"暂不支持该 PSD 版本（v{version}）")
        if depth in (16, 32):
            raise ValueError(f"暂不支持 {depth} 位 PSD")
        allowed_channels = _PSD_ALLOWED_CHANNELS.get((color_mode, depth))
        if allowed_channels is None:
            raise ValueError(f"暂不支持该 PSD 位深或颜色模式（{depth} 位，模式 {color_mode}）")
        if width <= 0 or height <= 0:
            raise ValueError("PSD 文件已损坏或缺少有效像素")
        if channels < min(allowed_channels):
            raise ValueError("PSD 文件缺少有效颜色通道")
        if channels not in allowed_channels:
            raise ValueError(f"暂不支持含额外通道/专色通道的 PSD（当前 {channels} 通道）")

        file_size = os.fstat(f.fileno()).st_size
        corrupt_msg = "PSD 文件已损坏或缺少合成图像（无法读取有效像素）"

        # 1. Color Mode Data 段：索引色必须包含完整 768 字节调色板，其他模式亦不得越界。
        color_err = "PSD 调色板数据缺失或损坏" if color_mode == 2 else corrupt_msg
        color_mode_data_len = _skip_psd_section(f, file_size, color_err)
        if color_mode == 2 and color_mode_data_len != 768:
            raise ValueError("PSD 调色板数据缺失或损坏")

        # 2. Image Resources 段 & 3. Layer and Mask Information 段
        _skip_psd_section(f, file_size, corrupt_msg)
        _skip_psd_section(f, file_size, corrupt_msg)

        # 4. Image Data 段：校验压缩方式及 RAW / RLE（PackBits）完整性
        raw_comp = f.read(_PSD_UINT16_STRUCT.size)
        if len(raw_comp) < _PSD_UINT16_STRUCT.size:
            raise ValueError(corrupt_msg)
        (compression,) = _PSD_UINT16_STRUCT.unpack(raw_comp)
        remaining = file_size - f.tell()

        row_bytes = (width + 7) // 8 if depth == 1 else width
        if compression == 0:
            expected_bytes = channels * height * row_bytes
            if remaining < expected_bytes:
                raise ValueError(corrupt_msg)
        elif compression == 1:
            total_rows = channels * height
            table_bytes = total_rows * _PSD_UINT16_STRUCT.size
            if remaining < table_bytes:
                raise ValueError("PSD 图像压缩数据损坏或不完整")
            table_raw = f.read(table_bytes)
            if len(table_raw) < table_bytes:
                raise ValueError("PSD 图像压缩数据损坏或不完整")
            row_lengths = struct.unpack(f">{total_rows}H", table_raw)
            data_remaining = remaining - table_bytes
            # PackBits 编码任意非空行（width >= 1）至少需 1 控制字节 + 1 像素字节 = 2 字节。
            if any(length < 2 for length in row_lengths) or sum(row_lengths) > data_remaining:
                raise ValueError("PSD 图像压缩数据损坏或不完整")
            # 逐行校验 PackBits 令牌边界与解码后字节数，防止行长度表错配导致通道错位或静默错色。
            for length in row_lengths:
                row_data = f.read(length)
                if len(row_data) < length or not _validate_packbits_row(row_data, row_bytes):
                    raise ValueError("PSD 图像压缩数据损坏或不完整")
        elif compression in (2, 3):
            raise ValueError("暂不支持 ZIP 压缩的 PSD（合成图像压缩方式不受支持）")
        else:
            raise ValueError(f"暂不支持该 PSD 压缩方式（方式 {compression}）")
    return True


@contextmanager
def _open_image(img_path):
    """统一打开图片并确保句柄与 mmap 立即释放；PSD 会提前校验合成图像是否可解码。"""
    path = Path(img_path)
    is_psd = _inspect_psd_header(path)
    try:
        img = Image.open(path)
    except (OSError, SyntaxError, ValueError, EOFError, struct.error, IndexError) as e:
        if is_psd or path.suffix.lower() == ".psd":
            raise ValueError("PSD 文件已损坏或缺少合成图像（无法读取有效像素）") from e
        raise
    try:
        if is_psd or img.format == "PSD":
            # Resource ID 1057 (Version Info): 前 4 字节版本号 + 第 5 字节 hasRealMergedData
            version_info = _get_psd_resource(img, 1057)
            if version_info is not None and len(version_info) >= 5 and version_info[4] == 0:
                raise ValueError("该 PSD 未包含合成图像（请在 Photoshop 中开启“最大化兼容”后重新保存）")
            if not img.tile:
                raise ValueError("PSD 缺少合成图像或压缩方式不受支持（请开启最大兼容性后重新保存）")
            try:
                img.load()
            except (OSError, SyntaxError, ValueError, EOFError, struct.error, IndexError) as e:
                raise ValueError("PSD 文件已损坏或缺少合成图像（无法读取有效像素）") from e
            # Resource ID 1047 (Transparency Index): 索引色 PSD 的透明色索引（2 字节大端 uint16）
            if img.mode == "P":
                trans_data = _get_psd_resource(img, 1047)
                if trans_data is not None and len(trans_data) >= 2:
                    trans_idx = struct.unpack(">H", trans_data[:2])[0]
                    if 0 <= trans_idx < 256:
                        img.info["transparency"] = trans_idx
        yield img
    finally:
        # 显式关闭以释放 fp 与 L/P RAW PSD 的 Windows mmap 句柄
        img.close()


# ==================== 核心逻辑 ====================
class core:
    def __init__(self):
        self.cf: Config = None
        pass

    def convert_image_path(self, image_path_list) -> list:
        """[filepath] -> [filename]"""
        return [os.path.basename(os.fspath(s).replace("\\", "/")) for s in image_path_list]

    def get_dir_images_path(self, path) -> list[str]:
        """找到文件夹里 Pillow 可读格式的图片名字, 如: ["yangchen0927-485gn2-1.jpg", ]"""
        readable_exts = _readable_image_extensions()
        return sorted(
            (
                name
                for name in os.listdir(path)
                if os.path.isfile(os.path.join(path, name))
                and os.path.splitext(name)[1].lower() in readable_exts
            ),
            key=_natural_key,
        )

    def merge_image(self, dirpath, image_names, name, b_OkOpen, b_DelOldFile, b_create_folder, b_add_date, b_add_index, format="jpg", quality=95):
        """
        ::param dirpath: "d:/test"
        ::param image_names 图片的名字或完整路径: "name.png" / "d:/other/name.png"
        ::param name 合成后图片的名字
        """
        # 防止没有图片或图片太少问题
        if len(image_names) < 2:
            messagebox.showerror("错误", "请确认好选择的内容.\n选择图片的总数, 必须大于1张.")
            return
        out_format = format.lower()
        # 兼容相对 dirpath 的文件名与跨目录完整路径
        input_paths = [os.fspath(n) if os.path.isabs(n) else os.path.join(dirpath, n) for n in image_names]

        # 打开并在上下文内转为独立内存图像，确保退出后释放文件句柄与 mmap（尤其是 PSD）。
        image_objs = []
        keep_alpha = False
        for p in input_paths:
            with _open_image(p) as im:
                if out_format == "png" and _has_transparency(im):
                    keep_alpha = True
                    image_objs.append(im.convert("RGBA"))
                else:
                    # 不透明图统一先转 RGB，避免 LAB->RGBA 等路径产生 alpha=0。
                    image_objs.append(im.convert("RGB"))
        # 获取所有图片高度并得出最高的图片
        size_y = max(im.size[1] for im in image_objs)
        # resize所有图片，等比放大，并计算宽度总和（等高图直接跳过以免无谓重采样）
        for i, im in enumerate(image_objs):
            if im.size[1] == size_y:
                continue
            ratio = size_y / im.size[1]
            image_objs[i] = im.resize((max(1, int(im.size[0] * ratio)), size_y))
        size_x_list = [im.size[0] for im in image_objs]
        size_x = 0
        # 合成图片并保存（PNG 含透明图时保留 RGBA，JPG 统一输出 RGB）。
        if keep_alpha:
            new_image = Image.new("RGBA", (sum(size_x_list), size_y), (0, 0, 0, 0))
            for im in image_objs:
                tile = im if im.mode == "RGBA" else im.convert("RGBA")
                new_image.paste(tile, (size_x, 0))
                size_x += tile.size[0]
        else:
            new_image = Image.new("RGB", (sum(size_x_list), size_y))
            for im in image_objs:
                tile = im if im.mode == "RGB" else im.convert("RGB")
                new_image.paste(tile, (size_x, 0))
                size_x += tile.size[0]

        # 创建 New 文件夹并计算不与已有文件或输入冲突的输出路径，排他保存防覆盖。
        save_dirpath = dirpath
        if b_create_folder:
            save_dirpath = os.path.join(save_dirpath, "New")
            os.makedirs(save_dirpath, exist_ok=True)
        # 新图片名字添加日期
        out_name = name
        if b_add_date:
            time_date = time.strftime("%y-%m-%d")
            out_name = f"{out_name}_{time_date}"
        if out_format == "png":
            save_kwargs = {"format": "PNG"}
        else:
            Image.init()
            save_format = Image.registered_extensions().get(f".{out_format}", "JPEG")
            save_kwargs = {"format": save_format, "quality": quality}
        index = 1 if b_add_index else 0
        while True:
            stem = out_name if index == 0 else f"{out_name}_{index:02d}"
            save_path = os.path.join(save_dirpath, f"{stem}.{out_format}")
            if os.path.lexists(save_path) or any(_is_same_file(save_path, p) for p in input_paths):
                index += 1
                continue
            created = False
            try:
                with open(save_path, "xb") as f:
                    created = True
                    new_image.save(f, **save_kwargs)
                break
            except FileExistsError:
                index += 1
            except Exception:
                if created:
                    try:
                        os.remove(save_path)
                    except OSError:
                        pass
                raise
        # 打开合并图片所在地
        if b_OkOpen:
            os.startfile(save_dirpath)
        # 删除旧文件（二次保护：按底层文件身份绝不删除刚生成的成品，并先按文件身份去重再删除）
        if b_DelOldFile:
            to_delete = []
            seen_norms = set()
            seen_identities = set()
            for p in input_paths:
                if _is_same_file(p, save_path):
                    continue
                norm_p = os.path.normcase(os.path.abspath(p))
                if norm_p in seen_norms:
                    continue
                try:
                    st = os.stat(p)
                    file_id = (st.st_dev, st.st_ino) if st.st_ino else None
                except OSError:
                    file_id = None
                if file_id is not None and file_id in seen_identities:
                    continue
                if file_id is None and any(_is_same_file(p, kept) for kept in to_delete):
                    continue
                seen_norms.add(norm_p)
                if file_id is not None:
                    seen_identities.add(file_id)
                to_delete.append(p)
            for p in to_delete:
                os.remove(p)

    def separator_rgb(self, img_path: str):
        dirpath, name = os.path.split(img_path)
        name, ext = os.path.splitext(name)
        Image.init()
        # 打开图像并在释放句柄前完成模式转换
        with _open_image(img_path) as img:
            img_format = img.format
            ext_format = Image.registered_extensions().get(ext.lower())
            # Pillow 不支持保存 PSD 等只读格式，分离出的通道统一保存为无损 PNG。
            use_png = (
                ext.lower() == ".psd"
                or not img_format
                or img_format not in Image.SAVE
                or not ext_format
                or ext_format not in Image.SAVE
            )
            out_ext = ".png" if use_png else ext
            save_format = "PNG" if use_png else ext_format
            # 不透明图先转 RGB 再转 RGBA，避免 LAB->RGBA 出现 alpha=0。
            rgb_im = img.convert("RGBA") if _has_transparency(img) else img.convert("RGB").convert("RGBA")
        # 分离RGB通道
        channels = rgb_im.split()
        # 保存分离后的通道为单独的图像文件；同组任一文件已存在时整组追加相同序号，排他写入防覆盖。
        suffix = ("R", "G", "B", "A")
        index = 0
        while True:
            stem = name if index == 0 else f"{name}_{index:02d}"
            savepaths = [os.path.join(dirpath, f"{stem}_{s}{out_ext}") for s in suffix]
            if any(os.path.exists(p) for p in savepaths):
                index += 1
                continue
            created = []
            try:
                for c, savepath in zip(channels, savepaths):
                    with open(savepath, "xb") as f:
                        created.append(savepath)
                        c.save(f, format=save_format)
                break
            except FileExistsError:
                for p in created:
                    try:
                        os.remove(p)
                    except OSError:
                        pass
                index += 1
            except Exception:
                for p in created:
                    try:
                        os.remove(p)
                    except OSError:
                        pass
                raise

    def flip_green(self, img_path, add_suffix=True, create_folder=False, *, skip_generated=False):
        """反转法线贴图的 G 通道，另存为无损 PNG，保留已有文件。"""
        path = Path(img_path)
        with _open_image(path) as img:
            if skip_generated and img.info.get("ImageMergeTool") == "FlipG":
                return None
            if img.mode not in ("RGB", "RGBA", "P"):
                if img.format == "PSD":
                    if img.mode in ("L", "1"):
                        raise ValueError("需要彩色贴图（不支持灰度 PSD）")
                    raise ValueError(f"暂不支持 {img.mode} 模式 PSD，需要 RGB/RGBA 彩色贴图")
                raise ValueError("需要彩色贴图")
            # Pillow 会把 16 位真彩色 PNG 解码为 8 位，避免无提示地降低精度。
            if img.format == "PNG" and any("16" in tile[3] for tile in img.tile):
                raise ValueError("暂不支持 16 位 PNG")
            if img.mode == "P" or "transparency" in img.info:
                img = img.convert("RGBA")
            # 每个通道一张查找表，G 映射为 255 - G，其他通道原样保留。
            keep = list(range(256))
            lut = keep + keep[::-1] + keep
            if img.mode == "RGBA":
                lut += keep
            flipped = img.point(lut)

            target = _flip_output_path(path, add_suffix, create_folder)
            if create_folder:
                target.parent.mkdir(exist_ok=True)
            output = target
            index = 1
            while output.exists():
                output = target.with_name(f"{target.stem}_{index:02d}.png")
                index += 1
            # 无后缀且放在原目录时，标记输出以便下次拖入文件夹时跳过。
            metadata = PngInfo()
            if not add_suffix and not create_folder:
                metadata.add_text("ImageMergeTool", "FlipG")
            with output.open("xb") as f:
                flipped.save(f, format="PNG", pnginfo=metadata)
            return output

    def flip_green_batch(self, paths, add_suffix=True, create_folder=False):
        selected = set(map(Path, paths))
        images = set()
        errors = []
        for path in selected:
            try:
                if path.is_dir():
                    # 文件夹批处理时跳过上次的输出，仍允许手动选择它们再次反转。
                    for item in path.iterdir():
                        if re.search(r"_FlipG(_\d+)?\.png$", item.name, re.I):
                            continue
                        if item.suffix.lower() in FLIP_EXTENSIONS and item.is_file():
                            images.add(item)
                elif path.suffix.lower() in FLIP_EXTENSIONS:
                    images.add(path)
                else:
                    errors.append(f"{path.name}：不支持该格式")
            except OSError as e:
                errors.append(f"{path.name}：{e}")

        count = 0
        for path in sorted(images):
            try:
                output = self.flip_green(path, add_suffix, create_folder, skip_generated=path not in selected)
                if output is not None:
                    count += 1
            except (OSError, ValueError, Image.DecompressionBombError) as e:
                errors.append(f"{path.name}：{e}")
        return count, errors


# ==================== GUI ====================
class App:
    def __init__(self, title, ver, suffix):
        self.cf = Config(title, 0, "./")
        self.core = core()
        self.core.cf = self.cf
        # GUI
        self.app = tk.Tk()
        self.app.title(f"{title} {ver} {suffix}")
        self.app.minsize(350, 0)  # 设置最低size
        self.tab_index = tk.IntVar()
        self.tab_index.set(int(self.cf.load("base", "tab_index", 0)))
        # Options
        self.name = tk.StringVar()
        self.name.set(self.cf.load("base", "name", "New"))
        # 名字列表（JSON 里直接存为 list）
        name_list = self.cf.load("base", "name_list", ["New"])
        if isinstance(name_list, str):  # 兼容旧的 "|" 分隔字符串
            name_list = [n for n in name_list.split("|") if n]
        self.name_list = name_list if name_list else ["New"]
        self.name_list = sorted(set(self.name_list), key=_natural_key)  # 去重+自然排序

        self.topmost_var = tk.BooleanVar(value=False)
        self.topmost_var.set(int(self.cf.load("base", "topmost_var", 0)))
        self.toggle_topmost()
        self.b_add_date = tk.IntVar()
        self.b_add_date.set(int(self.cf.load("base", "b_add_date", 1)))
        self.b_add_index = tk.IntVar()
        self.b_add_index.set(int(self.cf.load("base", "b_add_index", 1)))
        self.b_DelOldFile = tk.IntVar()
        self.b_DelOldFile.set(int(self.cf.load("base", "b_DelOldFile", 0)))
        self.b_OkOpen = tk.IntVar()
        self.b_OkOpen.set(int(self.cf.load("base", "b_OkOpen", 1)))
        self.b_create_folder = tk.IntVar()
        self.b_create_folder.set(int(self.cf.load("base", "b_create_folder", 1)))
        self.flip_add_suffix = tk.BooleanVar(value=self.cf.load("flip_green", "add_suffix", True))
        self.flip_create_folder = tk.BooleanVar(value=self.cf.load("flip_green", "create_folder", False))
        # 格式下拉框（默认 JPG）
        self.format = tk.StringVar()
        self.format.set(self.cf.load("base", "format", "JPG"))
        self.select_num_hint = tk.StringVar()
        self.select_num_hint.set("共选择: 0 张图片")
        self.select_images = []
        self.ftab_list = []
        self.create_widget()
        self.on_change_tab()
        # 绑定拖入事件
        windnd.hook_dropfiles(self.app, self.on_dropfile, True)
        self.app.protocol("WM_DELETE_WINDOW", self.on_close)

    def on_close(self):
        # Save data
        self.cf.save("base", "name", self.name.get())
        self.cf.save("base", "name_list", self.name_list)  # 直接存 list
        self.cf.save("base", "b_OkOpen", self.b_OkOpen.get())
        self.cf.save("base", "tab_index", self.tab_index.get())
        self.cf.save("base", "b_add_date", self.b_add_date.get())
        self.cf.save("base", "b_add_index", self.b_add_index.get())
        self.cf.save("base", "b_DelOldFile", self.b_DelOldFile.get())
        self.cf.save("base", "b_create_folder", self.b_create_folder.get())
        self.cf.save("flip_green", "add_suffix", self.flip_add_suffix.get())
        self.cf.save("flip_green", "create_folder", self.flip_create_folder.get())
        self.cf.save("base", "format", self.format.get())
        self.cf.save("base", "topmost_var", self.topmost_var.get())

        # Exit
        self.app.quit()
        sys.exit()

    def on_open_config(self):
        path = self.cf.get_filepath()
        if os.path.exists(path):
            os.startfile(path)

    def on_about(self):
        web.open("https://github.com/745692208/ImageMergeTool")

    def on_change_tab(self):
        index = self.tab_index.get()
        for ftab in self.ftab_list:
            ftab.pack_forget()
        self.ftab_list[index].pack(side="top", fill="both", expand=1)

    def on_select_files(self):
        patterns = " ".join(f"*{ext}" for ext in SUPPORTED_EXTENSIONS)
        files = filedialog.askopenfilenames(title="Select Image file", filetypes=(("Image", patterns),))
        self.select_images = files
        self.select_num_hint.set(f"共选择: {len(files)} 张图片")
        print(files)

    def on_dropfile(self, ls):
        print(ls)
        ls = [i.decode("gbk").replace("\\", "/") if isinstance(i, bytes) else i.replace("\\", "/") for i in ls]
        ls.sort()
        if self.tab_index.get() == 2:
            self._run_flip_green(ls)
            return
        self.select_images = ls
        self.on_run()

    def on_add_name(self):
        """把当前输入框的名字添加到下拉列表"""
        name = self.name.get().strip()
        if not name:
            messagebox.showwarning("提示", "名字不能为空")
            return
        if name in self.name_list:
            messagebox.showinfo("提示", "该名字已存在")
            return
        self.name_list.append(name)
        self.name_list = sorted(set(self.name_list), key=_natural_key)  # 自然排序
        self.name_combobox["values"] = self.name_list

    def on_del_name(self):
        """从下拉列表删除当前名字"""
        name = self.name.get().strip()
        if name in self.name_list:
            self.name_list.remove(name)
            self.name_list = sorted(set(self.name_list), key=_natural_key)  # 自然排序
            self.name_combobox["values"] = self.name_list
            # 删除后自动选中列表中的第一个（如果还有）
            if self.name_list:
                self.name.set(self.name_list[0])
            else:
                self.name.set("")
        else:
            messagebox.showinfo("提示", "列表中没有该名字")

    def on_run(self):
        filepaths = [i for i in self.select_images if os.path.isfile(i)]
        dirpaths = [i for i in self.select_images if os.path.isdir(i)]
        dir_errors = []
        if self.tab_index.get() == 0:
            # file path：保留各文件完整路径，输出目录固定为首个文件所在目录，避免跨目录读错或误删。
            if filepaths:
                resolved_files = [os.path.abspath(p) for p in filepaths]
                dirpath = os.path.dirname(resolved_files[0])
                self.merge_image(dirpath, resolved_files)
            # dir path
            for path in dirpaths:
                try:
                    names = self.core.get_dir_images_path(path)
                except OSError as e:
                    dir_errors.append(f"{path}：{e}")
                    continue
                self.merge_image(path, names)
            if dir_errors:
                details = "\n".join(dir_errors[:3])
                messagebox.showwarning("读取文件夹失败", f"以下 {len(dir_errors)} 个文件夹无法读取：\n{details}")
        elif self.tab_index.get() == 1:
            targets = list(filepaths)
            for path in dirpaths:
                try:
                    names = self.core.get_dir_images_path(path)
                except OSError as e:
                    dir_errors.append(f"{path}：{e}")
                    continue
                targets.extend(os.path.join(path, n) for n in names)
            if targets:
                self._separate_paths(targets)
            if dir_errors:
                details = "\n".join(dir_errors[:3])
                messagebox.showwarning("读取文件夹失败", f"以下 {len(dir_errors)} 个文件夹无法读取：\n{details}")

    def merge_image(self, dirpath, names):
        # 根据下拉框选择决定格式
        fmt = "jpg" if self.format.get().upper() == "JPG" else "png"
        try:
            self.core.merge_image(
                dirpath,
                names,
                self.name.get(),
                self.b_OkOpen.get(),
                self.b_DelOldFile.get(),
                self.b_create_folder.get(),
                self.b_add_date.get(),
                self.b_add_index.get(),
                fmt,
            )
        except (OSError, ValueError, Image.DecompressionBombError) as e:
            messagebox.showerror("合并失败", str(e))

    def toggle_topmost(self):
        # 获取当前状态并取反
        self.app.attributes("-topmost", self.topmost_var.get())

    def create_widget(self):
        # GUI初始化
        menubar = tk.Menu(self.app)
        options = tk.Menu(menubar, tearoff=0)
        options.add_command(label="Open.ini", command=self.on_open_config)
        options.add_command(label="About", command=self.on_about)
        menubar.add_cascade(label="可拖入图片文件或图片文件夹", menu=options)
        self.app["menu"] = menubar
        # 第零行 标签容器 and 创建标签
        fTab = tk.Frame(self.app)
        fTab.pack(side="top", fill="x")
        for i, name in enumerate(["合并图片", "分离颜色通道", "反转 G 通道"]):
            ttk.Radiobutton(fTab, text=name, value=i, variable=self.tab_index, command=self.on_change_tab).pack(side="left")

        # 置顶
        self.pin_chk = tk.Checkbutton(fTab, text="📌", variable=self.topmost_var, command=self.toggle_topmost)
        self.pin_chk.pack(side="right")

        # Tab 1 合并图片
        # 第一行 选择图片
        tab1_0 = ttk.Frame(self.app)
        tab1_0.pack(side="top", fill="x")
        self.ftab_list.append(tab1_0)
        tab1_1_select = ttk.LabelFrame(tab1_0, text="Select Images")
        tab1_1_select.pack(side="top", fill="x")
        tk.Label(tab1_1_select, textvariable=self.select_num_hint, anchor="w").pack(side="left", fill="x", expand=1)
        ttk.Button(tab1_1_select, text="选择文件", command=self.on_select_files).pack(side="left")
        # 第二行 选项
        tab1_2_options = ttk.LabelFrame(tab1_0, text="Option")
        tab1_2_options.pack(side="top", fill="both", expand=1)
        f_name = ttk.Frame(tab1_2_options)
        f_name.pack(side="top", fill="x")
        tk.Label(f_name, text="名字: ").pack(side="left")
        # 可编辑下拉框：既能手动输入，也能从列表选择
        self.name_combobox = ttk.Combobox(f_name, textvariable=self.name, values=self.name_list)
        self.name_combobox.pack(side="left", fill="x", expand=1)
        ttk.Button(f_name, text="+", width=2, command=self.on_add_name).pack(side="left")
        ttk.Button(f_name, text="-", width=2, command=self.on_del_name).pack(side="left")
        # 选项第二行
        row = tk.Frame(tab1_2_options)
        row.pack(side="top", fill="x")
        # 格式下拉框（只读，不允许手动输入，默认 JPG）
        ttk.Label(row, text="格式: ").pack(side="left")
        self.format_combobox = ttk.Combobox(row, textvariable=self.format, values=["JPG", "PNG"], width=5, state="readonly")
        self.format_combobox.pack(side="left")
        # 其它
        ttk.Checkbutton(row, text="添加日期", variable=self.b_add_date).pack(side="left")
        ttk.Checkbutton(row, text="添加序号", variable=self.b_add_index).pack(side="left")
        # 选项第三行
        lf_cb = tk.Frame(tab1_2_options)
        lf_cb.pack(side="top", fill="x")
        ttk.Checkbutton(lf_cb, text="删除旧文件", variable=self.b_DelOldFile).pack(side="left")
        ttk.Checkbutton(lf_cb, text="创建New文件夹", variable=self.b_create_folder).pack(side="left")
        ttk.Checkbutton(lf_cb, text="完成后打开文件夹", variable=self.b_OkOpen).pack(side="left")

        lf_button = tk.Frame(tab1_2_options)
        # lf_button.pack(side="bottom", fill="both", expand=1)
        lf_button.pack(fill="both", expand=1)
        ttk.Button(lf_button, text="合并", command=self.on_run).pack(fill="both", expand=1)

        # ==================== Tab 2 分离颜色通道 ====================
        tab2 = ttk.Frame(self.app)
        tab2.pack(side="top", fill="both", expand=1)
        self.ftab_list.append(tab2)
        tab2_hint = ttk.LabelFrame(tab2, text="分离颜色通道")
        tab2_hint.pack(fill="both", expand=1)
        ttk.Label(tab2_hint, text="拖入图片或文件夹即可分离 RGBA 通道").pack(pady=6)
        ttk.Button(tab2_hint, text="选择图片并分离", command=self._run_separate).pack(fill="both", expand=1)

        # ==================== Tab 3 反转 G 通道 ====================
        tab3 = ttk.LabelFrame(self.app, text="法线贴图（DirectX ↔ OpenGL）")
        self.ftab_list.append(tab3)
        self.flip_status = tk.StringVar(value="拖入贴图或文件夹，仅反转绿色通道（G）")
        ttk.Label(tab3, textvariable=self.flip_status).pack(pady=(6, 2))
        flip_options = ttk.Frame(tab3)
        flip_options.pack(pady=3)
        ttk.Checkbutton(
            flip_options, text="添加 _FlipG 后缀", variable=self.flip_add_suffix, command=self._update_flip_preview
        ).pack(side="left", padx=6)
        ttk.Checkbutton(
            flip_options, text="新建 FlipG 文件夹", variable=self.flip_create_folder, command=self._update_flip_preview
        ).pack(side="left", padx=6)
        self.flip_preview = tk.StringVar()
        self._update_flip_preview()
        ttk.Label(tab3, textvariable=self.flip_preview).pack(pady=(0, 6))
        ttk.Button(tab3, text="选择贴图并反转", command=self._run_flip_green).pack(fill="both", expand=1)

    def _update_flip_preview(self):
        output = _flip_output_path(Path("原目录/原名.png"), self.flip_add_suffix.get(), self.flip_create_folder.get())
        self.flip_preview.set(f"{output}（重名自动加序号）")

    def _run_flip_green(self, paths=None):
        if paths is None:
            patterns = " ".join(f"*{ext}" for ext in FLIP_EXTENSIONS)
            paths = filedialog.askopenfilenames(title="选择法线贴图", filetypes=(("贴图", patterns),))
        if not paths:
            return
        count, errors = self.core.flip_green_batch(
            paths, add_suffix=self.flip_add_suffix.get(), create_folder=self.flip_create_folder.get()
        )
        self.flip_status.set(f"已反转 {count} 张贴图" if count or errors else "未找到 PNG、JPG、JPEG、TGA 或 PSD 贴图")
        if errors:
            details = "\n".join(errors[:3])
            messagebox.showwarning("反转 G 通道", f"成功 {count} 张，失败 {len(errors)} 张。\n{details}")

    def _separate_paths(self, paths):
        count = 0
        errors = []
        for f in paths:
            try:
                self.core.separator_rgb(f.replace("\\", "/"))
                count += 1
            except (OSError, ValueError, Image.DecompressionBombError) as e:
                errors.append(f"{Path(f).name}：{e}")
        if errors:
            details = "\n".join(errors[:3])
            messagebox.showwarning("分离颜色通道", f"成功 {count} 张，失败 {len(errors)} 张。\n{details}")
        elif count:
            messagebox.showinfo("完成", "通道分离完成")

    def _run_separate(self):
        patterns = " ".join(f"*{ext}" for ext in SUPPORTED_EXTENSIONS)
        files = filedialog.askopenfilenames(title="Select Image file", filetypes=(("Image", patterns),))
        if files:
            self._separate_paths(files)

    def run(self):
        self.app.mainloop()


if __name__ == "__main__":
    app = App("ImageMergeTool", "2.4.4", "")
    app.run()
