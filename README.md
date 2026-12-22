# ImageMergeTool
支持横向合并图片、分离 RGBA 通道和反转法线贴图的 G 通道。

 ![GUI](./res/imagetools.png "用户界面")

## 反转 G 通道

选中「反转 G 通道」，拖入贴图或文件夹，也可以点击「选择贴图并反转」多选文件。工具按 `G = 255 - G` 转换法线贴图，保留 R、B 和透明度，可用于切换 DirectX 和 OpenGL 法线方向。

支持 8 位彩色 PNG、JPG、JPEG 和 TGA，统一保存为 PNG。拖入文件夹只处理当前层的贴图，并跳过已有的反转结果。

「添加 _FlipG 后缀」和「新建 FlipG 文件夹」可以独立勾选。工具会显示保存路径示例，并记住上次的选择。以 `Stone.png` 为例，输出路径相对于原图所在目录。

| 添加后缀 | 新建文件夹 | 输出示例 |
| --- | --- | --- |
| 是（默认） | 否（默认） | `Stone_FlipG.png` |
| 否 | 是 | `FlipG/Stone.png` |
| 是 | 是 | `FlipG/Stone_FlipG.png` |
| 否 | 否 | `Stone_01.png` |

遇到同名文件时自动加序号，保留原图和已有结果。
