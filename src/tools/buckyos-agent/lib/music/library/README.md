# 视频剪辑备用配乐

这 10 段电子器乐循环来自 Abstraction（Benjamin Burnes）在 Tallbeard Studios 发布的 [FREE Music Loop Bundle](https://tallbeard.itch.io/music-loop-bundle)。以下链接可以直接打开对应的本地 MP3。

| 场景 | 曲名 | 单圈时长 | 作者素材包中的原文件 |
| --- | --- | ---: | --- |
| 旁白、讲解、安静氛围 | [Seaside](seaside.mp3) | 26.664 秒 | `Week 26 - Seaside ENDLESS WAVES.ogg` |
| 旅行、航拍、自然风光 | [Freefall](freefall.mp3) | 30.000 秒 | `Week 21 - Freefall WHAT A VIEW.ogg` |
| 家庭、生日、欢庆 | [The Good Life](the-good-life.mp3) | 22.584 秒 | `Week 43 - The Good Life SUMMER DAYS.ogg` |
| 婚礼、团圆、温暖片段 | [Heart-Shaped](heart-shaped.mp3) | 22.728 秒 | `Week 29 - Heart-Shaped PALPATATIONS.ogg` |
| 回忆、纪念、离别 | [Reverence](reverence.mp3) | 49.344 秒 | `Week 35 - Reverence ENDLESS.ogg` |
| 运动、竞速、快剪 | [Slipstream](slipstream.mp3) | 20.880 秒 | `Week 49 - Slipstream FAST LANE.ogg` |
| 科技、产品、演示 | [Workshop](workshop.mp3) | 22.584 秒 | `Week 23 - Workshop BREADBOARD.ogg` |
| 亲子、萌宠、喜剧 | [Mischief](mischief.mp3) | 8.352 秒 | `Week 10 - Mischief MELODY.ogg` |
| 悬疑、推理、紧张片段 | [Cloak of Darkness](cloak-of-darkness.mp3) | 13.704 秒 | `Week 4 - Cloak of Darkness STAGE 2.ogg` |
| 城市、美食、日常 | [Schmoovin](schmoovin.mp3) | 33.696 秒 | `Week 37 - Schmoovin.ogg` |

## 来源与授权

2026-12-24 核对了[作者的公有领域声明](https://tallbeard.itch.io/music-loop-bundle)和[原始曲目清单](https://html-classic.itch.zone/html/9601284-2843195/config.json)。声明涵盖包中音乐的著作权及相关权利，采用 [CC0 1.0 Universal](https://creativecommons.org/publicdomain/zero/1.0/deed.zh-hans)。可商用、修改和再分发，无需署名。此声明仅适用于该素材包。

作者说明不为 AI、机器学习、NFT 相关项目或原样转售背书。本库只把既有录音用于视频混音。模型不接收曲库音频。愿意署名时可写 “Music by Abstraction · https://tallbeard.itch.io/music-loop-bundle”。

## 出片处理

按照配乐提示词、故事与相关镜头标题依次匹配中英文关键词，未匹配时使用《Seaside》。选择仅在本地完成。曲库配乐沿用原轨道的入点、音量、淡入淡出和对白处的音量设置，不随剧情重新作曲。

原始 Ogg 循环以周期重采样对齐到最近的完整帧，调整到约 −18 LUFS，再以 48 kHz 双声道、160 kbps 固定码率编码。每帧 480 字节、24 毫秒。关闭 MP3 位储存（bit reservoir）、Xing 和 ID3，保留连续编码的中间一圈，消除每次独立编码产生的首尾填充。出片时按需拼接整圈，由混音器裁到目标时长。普通 MP3 文件不一定能这样拼接。

项目中的 `lib/music/library.ts` 保存分发文件的 SHA-256，换曲后需同步更新。新文件需满足相同的授权与编码条件，并通过 `deno test --allow-read lib/music/library_test.ts`。
