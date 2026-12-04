---
name: doc-translate
description: 把 doc/、sdk/ 里的中文原稿（zh_CN/）翻译成英文和其他语言，或重新生成来源已经变了的译文；也用于更新各语言的目录页。
---

# doc/、sdk/ 的翻译任务

`doc/`、`sdk/` 的中文稿在各自的 `zh_CN/` 下，是原文；英文直接放在 `doc/`、`sdk/` 下，其他语言放在 `<locale>/` 下（目前是 `fr/`），路径与中文稿相同：

| 中文原稿 | 英文 | 法文 |
| --- | --- | --- |
| `doc/zh_CN/overview.md` | `doc/overview.md` | `doc/fr/overview.md` |
| `sdk/zh_CN/enterprise/deploy.md` | `sdk/enterprise/deploy.md` | `sdk/fr/enterprise/deploy.md` |

译文只由这个任务生成，内容的修改只进中文稿。分工与规则见 `AGENTS.md` 的“文档的分工与联动维护”。

## 找出要翻译的文章

```bash
python3 src/tools/doc_translations.py check
```

列出每种语言缺少的译文、来源已经变了的译文（stale）、没有来源行的译文、来源已经删除的译文（orphaned），以及目录页里需要改的链接。先英文，后其他语言；第三方开发者最先读的几篇（`doc/overview.md`、`sdk/dev-environment.md`、`sdk/buckyos-in-brief.md`、`sdk/app-types.md`）先译。

## 输入

- 一篇中文原稿；
- 术语表 `doc/zh_CN/glossary.md`：每个术语在英文、法文里的写法以它为准；表里没有的新术语，先补进中文术语表，再翻译；
- 重新翻译时，旧的译文：没有变化的段落保持原来的译法，只改来源里变了的部分。

## 输出

1. 第一行是来源行，用脚本生成，不要手写：

   ```bash
   python3 src/tools/doc_translations.py header doc/zh_CN/overview.md
   # <!-- source: doc/zh_CN/overview.md blob: 0123… -->
   ```

   哈希是中文稿当前内容的 git blob 哈希。中文稿在翻译之后又改了，就要重新生成来源行并核对译文。
2. 从第二行起是译文。

## 翻译规则

- **忠实。** 不增、不删、不改写观点；原文的结构（标题、表格、列表、代码块、引用块）一一对应。原文有错时不在译文里改，在回复里报告，由中文稿修正后再译。
- **不翻译的内容。** 代码块、命令、路径、配置键、服务名、类型名、接口名、日志与报错原文照抄。代码块里的中文注释和中文占位文字要翻译。
- **界面文字。** 文章引用 BuckyOS 界面上的按钮、菜单、字段时，用该语言界面的实际文案：Desktop 在 `src/frame/desktop/src/i18n/`（`locales/<lang>.json` 和各模块的 `.ts`），激活页在 `src/kernel/node_active/res/`。找不到对应文案的，按术语表翻译并在回复里列出。
- **固定写法。** 规划标记和文末几节的标题照下表：

  | 中文 | English | Français |
  | --- | --- | --- |
  | `> **规划：**` | `> **Planned:**` | `> **Prévu :**` |
  | `> **规划（部分实现）：**` | `> **Planned (partly implemented):**` | `> **Prévu (partiellement implémenté) :**` |
  | 标题后的“（规划）” | ` (planned)` | ` (prévu)` |
  | `## 对应实现` | `## Implementation` | `## Implémentation` |
  | `## 深入阅读` | `## Further reading` | `## Pour aller plus loin` |
  | 深入阅读的说明句 | The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative. | Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi. |

- **链接。** 文章之间的相对链接改成指向同一语言的译文：中文稿里的 `kernel-scheduler.md` 在英文里仍是 `kernel-scheduler.md`；`../../sdk/zh_CN/runtime.md` 在英文里是 `../sdk/runtime.md`，在法文里是 `../../sdk/fr/runtime.md`。指向 `design/`、代码和外部网址的链接按新位置重算相对路径（英文稿比中文稿少一级目录），目标不变。链接到本语言还没有译文的文章时，仍然链接本语言的路径（译文随后补上），不要指回中文稿。
- **锚点。** 链接里的 `#锚点` 换成目标文章译文里对应标题的锚点（GitHub 规则：小写，空格变 `-`，去掉标点）。
- **风格。** 英文用平实的技术英语，短句，不加营销语气；法文同样，使用法语排版习惯：`: ; ? !` 前和 `« »` 内侧用不换行空格（U+00A0），撇号用 `’`；代码、命令和链接目标里不改。上表法文一列里的空格也是 U+00A0。
- **中文稿里不应出现的东西**（内部过程、TODO 编号、日期化的裁决记录）如果出现了，照译，并在回复里报告。

## 目录页

各语言的目录页（`doc/README.md`、`sdk/README.md`、`doc/fr/README.md`……）是中文目录页 `zh_CN/README.md` 的译文，另有一条规则：**列出全部文章，本语言还没有译文的那一行链接到中文稿，并在行末标 `Chinese only`**（法文页写 `en chinois uniquement`）。不放空的占位文件。每次新增译文后，把目录页里对应的 `Chinese only` 去掉、链接改到译文；`check` 会列出没改的地方。

## 完成后

- 再跑一次 `python3 src/tools/doc_translations.py check`，确认刚翻译的文章是 current，目录页没有问题。
- 检查译文里的相对链接都能打开（目标文件存在）。
- 回复：翻译了哪些文章、哪些界面文字没找到对应文案、原文里发现的问题。
