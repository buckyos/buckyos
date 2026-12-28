# Jarvis Media DV 测试素材

这些文件专用于真实环境测试。图片和音频是项目生成的夹具；MP4 来自 MDN 的 CC0 测试媒体：

| 文件 | 内容与用途 |
|---|---|
| `image_primary.png` | 粉色花朵、岩石和绿叶，用于图片理解、编辑和图生视频 |
| `image_secondary.png` | 蓝天、山地和盘山公路，与主图明显不同，用于附件归属测试 |
| `image_ocr.png` | 仅包含 `BUCKYOS-DV-4827`，用于文字识别 |
| `audio_sfx.wav` | 合成蜂鸣、敲击和环境底噪，没有人声，用于非语音置信度测试 |
| `audio_speech.wav` | 中文系统语音朗读“今天的测试编号是四八二七”，用于 ASR/TTS 串联测试 |
| `voice_note.webm` | `audio_speech.wav` 的 WebM/Opus 重编码，Chrome 和 Android 录语音条的格式，用于语音条提问 |
| `voice_note.m4a` | `audio_speech.wav` 的 M4A/AAC 重编码，Safari 和 iPhone 录语音条的格式，用于语音条提问 |
| `video_fresh.mp4` | 花朵随风运动的 H.264 MP4，作为默认视频理解、转换和上传视频续写素材 |
| `video_subtitle.vtt` | 包含事实码 `AICC-SUBTITLE-2468` 的 WebVTT，用于视频与字幕多附件绑定 |
| `document_facts.md` | 包含固定事实码 `AICC-DOC-7319`、负责人和预算的 Markdown 文档 |
| `archive_mixed.zip` | 包含固定事实码 `AICC-ZIP-8642`、中英文文档、CSV、图片和空目录的 ZIP |

ZIP 安全边界场景还复用 `../aicc_test/fixtures/zip_*.zip` 中的确定性单文档、多文档、嵌套、空、损坏、加密标志、路径穿越、超文件数、高压缩比和超深目录 fixture；其大小与 SHA-256 由 AICC acceptance fixture manifest 校验。

PNG、无人声音效、Markdown 和 ZIP 可运行 `python generate_assets.py` 确定性重建。`audio_speech.wav` 使用 Windows SAPI 的 Microsoft Huihui 中文语音生成，因为可理解的 ASR 输入不适合用简单波形合成。

两个语音条素材由 `audio_speech.wav` 重编码得到：`ffmpeg -i audio_speech.wav -c:a libopus -b:a 32k voice_note.webm` 和 `ffmpeg -i audio_speech.wav -c:a aac -b:a 32k voice_note.m4a`。它们的容器和视频文件相同（WebM、MP4），语音条场景正是用来验证这一点不影响转写。

`video_fresh.mp4` 来源：[`MDN interactive examples / cc0-videos / flower.mp4`](https://interactive-examples.mdn.mozilla.net/media/cc0-videos/flower.mp4)，许可为 CC0 / Public Domain。它不由生成脚本重建，SHA-256 为 `0cd83d944a6ca7822b4a8306cecc60a36e859b041f6702c6a1ad9ead78924451`。

提交这些素材前应保持文件名和语义稳定；测试场景依赖素材之间的显著差异以及 OCR/语音中的固定编号。
