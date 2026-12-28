#!/usr/bin/env python3
"""按 manifest.json 准备样本集（计划 §5.4）。

    python3 samples/build.py --out samples/data [--real <真实素材目录>] [--only S-BIG] [--skip-big]

每个样本的 source 决定它从哪来：

    repo:<仓库内路径>              从仓库复制（多是测试夹具）
    real:<文件名>                  从 --real 指定的真实素材目录复制（iPhone 实拍、扫描件、真实文档）
    gen:random                     随机内容，大小由 bytes 给出
    gen:smallfiles                 count 个小文件，合计约 bytes
    gen:deep                       levels 层深的目录，最底层一个文本文件
    gen:names                      文件名带中文、日文、空格、emoji 和超长名的一组文件
    gen:text                       文本文件，内容是 content 字段
    gen:sales                      销售数据 CSV：rows 行，seed 不同内容不同、结构相同
    gen:report-<en|cn|ja>          英文 / 中文 / 日文的 Word（标题、列表、表格、图片），经 LibreOffice 生成
    gen:slides-<en|cn>             英文 / 中文的 PPT（5 页：标题、文字、图片、表格、结尾），经 LibreOffice 生成
    gen:concat-pdf                 把仓库里 glob（逗号分隔几个）匹配的文本按顺序拼起来，转成 PDF（数百页的长 PDF）
    gen:sales-xlsx / gen:sales-ods 同 gen:sales 的数据写成 xlsx / ods（不要 LibreOffice Calc）
    pdfpass:<源样本>                LibreOffice 导出带打开密码的 PDF，密码是 password 字段
    scanpdf:<源 PDF>               把源 PDF 每页渲染成 JPEG 再装回 PDF：像扫描件，没有文字层（要 pdftoppm）
    zipcrypto:<源样本,...>         带密码的 zip（传统 ZipCrypto 加密，各家解压软件都认），密码是 password 字段
    truncate:<源样本>               源样本截掉后半截（损坏的文件）
    7z:<源样本,...>                用 7z 打包：format 是 7z 或 zip，可带 password（7z 不在时试 bsdtar，都没有记为缺失）
    ffmpeg:<参数>                  用 ffmpeg 生成，参数里 {out} 是输出路径
    soffice:<manifest 里的源样本>    用 LibreOffice 转成 path 的扩展名对应的格式
    zip:<源样本,...>               用 Python 打 zip（不能加密）；有 encoding 字段时文件名按这个旧编码写、不带 UTF-8 标志
    targz:<源样本,...>             打 tar.gz
    manual                         只能人工准备，见 what 字段

source 失败时试 fallback（同样的写法），例如真实素材缺了就用生成的。已经存在的样本不重建。准备完用 `python3 tools/rtp.py samples --dir <out>` 核对。
只用 Python 标准库；ffmpeg、soffice（含 Writer、Impress、Calc）、pdftoppm、7z 不在时，对应的样本记为缺失。
"""
from __future__ import annotations

import argparse
import base64
import datetime as dt
import json
import os
import random
import shutil
import subprocess
import sys
import tarfile
import struct
import tempfile
import zipfile
import zlib
from pathlib import Path
from xml.sax.saxutils import escape

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent.parent
MANIFEST = HERE / "manifest.json"

LONG = "很长的文件名" * 18
ODD_NAMES = [
    "中文文件名.txt",
    "name with  spaces .txt",
    "emoji 🎉📁.txt",
    f"{LONG}.txt",
    "带#号&和%百分号.txt",
    "Ünïcödé-ñame.txt",
    "日本語のファイル名.txt",
    "ﾊﾝｶｸｶﾅ.txt",
    ".hidden-start.txt",
    "trailing-dot..txt",
    "ends-with-dot.",
]


def write_random(path: Path, size: int):
    path.parent.mkdir(parents=True, exist_ok=True)
    chunk = 1 << 20
    with path.open("wb") as f:
        left = size
        while left > 0:
            n = min(chunk, left)
            f.write(os.urandom(n))
            left -= n


def soffice_convert(src: Path, target: Path, convert_to: str = "") -> tuple[bool, str]:
    exe = shutil.which("soffice") or shutil.which("libreoffice")
    if not exe:
        return False, "没有 LibreOffice"
    fmt = target.suffix.lstrip(".")
    convert_to = convert_to or fmt
    with tempfile.TemporaryDirectory() as tmp:
        profile = Path(tmp) / "profile"
        r = subprocess.run([exe, f"-env:UserInstallation={profile.as_uri()}", "--headless", "--convert-to", convert_to, "--outdir", tmp, str(src)],
                           capture_output=True, text=True, timeout=600)
        produced = Path(tmp) / f"{src.stem}.{fmt}"
        if r.returncode != 0 or not produced.exists():
            err = r.stderr.strip()
            if "could not be loaded" in err:
                return False, f"LibreOffice 打不开 {src.suffix}（缺 Calc / Impress / Writer 组件？）"
            return False, (err.splitlines()[-1][:200] if err else "LibreOffice 转换失败")
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.move(str(produced), target)
    return True, "LibreOffice 转换"


def test_png(size: str = "640x360") -> bytes:
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "img.png"
        subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", f"testsrc=size={size}:rate=1", "-frames:v", "1", str(out)], check=True)
        return out.read_bytes()


ODF_NS = ('xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" '
          'xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" '
          'xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" '
          'xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" '
          'xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0"')
# 生成的 Word、PPT 里的文字。英文为主，中文、日文各一份（environment.md §2.8）
REPORT = {
    "en": {
        "title": "Quarterly Project Report",
        "intro": "This report sums up the project's progress in Q3. The meeting notes say the budget still needs sign-off from Finance.",
        "progress": "Progress", "items": ["Requirements research done", "Prototype passed review", "Launch next month"],
        "budget": "Budget", "photo": "Site photo",
        "table": [["Item", "Owner", "Budget (USD)"], ["Requirements research", "Lin", "4827"], ["Prototype design", "Wang", "12000"], ["Launch", "Zhang", "8000"]],
    },
    "cn": {
        "title": "季度项目报告",
        "intro": "本报告汇总第三季度的项目进展。会议纪要里写着：预算还差财务确认。",
        "progress": "进展", "items": ["完成需求调研", "原型通过评审", "下个月上线"],
        "budget": "预算", "photo": "现场照片",
        "table": [["项目", "负责人", "预算（元）"], ["需求调研", "林", "4827"], ["原型设计", "王", "12000"], ["上线", "张", "8000"]],
    },
    "ja": {
        "title": "四半期プロジェクト報告",
        "intro": "第3四半期のプロジェクトの進捗をまとめます。議事録によると、予算はまだ経理の承認待ちです。",
        "progress": "進捗", "items": ["要件調査を完了", "プロトタイプがレビューを通過", "来月リリース"],
        "budget": "予算", "photo": "現場の写真",
        "table": [["項目", "担当", "予算（円）"], ["要件調査", "林", "4827"], ["プロトタイプ設計", "佐藤", "12000"], ["リリース", "鈴木", "8000"]],
    },
}
SLIDES = {
    "en": ["Quarterly Review", "Goal", "Turn scattered materials into a project space you can keep working in", "Site photo", "Budget", "Thank you"],
    "cn": ["季度汇报", "目标", "把散落的材料整理成一个能继续做的项目空间", "现场照片", "预算", "谢谢"],
}


def odf_table(rows) -> str:
    cell = lambda t: f'<table:table-cell office:value-type="string"><text:p>{escape(t)}</text:p></table:table-cell>'
    return (f'<table:table table:name="T1"><table:table-column table:number-columns-repeated="{len(rows[0])}"/>'
            + "".join("<table:table-row>" + "".join(cell(c) for c in r) + "</table:table-row>" for r in rows) + "</table:table>")


def odf_image(width_cm: float, height_cm: float, x: str = "", y: str = "") -> str:
    data = base64.b64encode(test_png()).decode()
    pos = f' svg:x="{x}" svg:y="{y}"' if x else ' text:anchor-type="as-char"'
    return f'<draw:frame draw:name="img1"{pos} svg:width="{width_cm}cm" svg:height="{height_cm}cm"><draw:image><office:binary-data>{data}</office:binary-data></draw:image></draw:frame>'


def report_fodt(lang: str) -> str:
    t = REPORT[lang]
    h = lambda level, text: f'<text:h text:style-name="Heading_20_{level}" text:outline-level="{level}">{escape(text)}</text:h>'
    body = (
        h(1, t["title"]) + f'<text:p>{escape(t["intro"])}</text:p>'
        + h(2, t["progress"])
        + "<text:list>" + "".join(f"<text:list-item><text:p>{escape(i)}</text:p></text:list-item>" for i in t["items"]) + "</text:list>"
        + h(2, t["budget"]) + odf_table(t["table"])
        + h(2, t["photo"]) + f'<text:p>{odf_image(12, 6.75)}</text:p>'
    )
    return f'<?xml version="1.0" encoding="UTF-8"?><office:document {ODF_NS} office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text"><office:body><office:text>{body}</office:text></office:body></office:document>'


def slides_fodp(lang: str) -> str:
    def box(x, y, w, h, t):
        return f'<draw:frame svg:x="{x}cm" svg:y="{y}cm" svg:width="{w}cm" svg:height="{h}cm"><draw:text-box><text:p>{escape(t)}</text:p></draw:text-box></draw:frame>'
    title, goal, goal_text, photo, budget, thanks = SLIDES[lang]
    pages = [
        box(2, 6, 24, 3, title),
        box(2, 1, 24, 2, goal) + box(2, 4, 24, 6, goal_text),
        box(2, 1, 24, 2, photo) + odf_image(16, 9, "5cm", "4cm"),
        box(2, 1, 24, 2, budget) + f'<draw:frame svg:x="2cm" svg:y="4cm" svg:width="20cm" svg:height="6cm">{odf_table(REPORT[lang]["table"])}</draw:frame>',
        box(2, 6, 24, 3, thanks),
    ]
    return (f'<?xml version="1.0" encoding="UTF-8"?><office:document {ODF_NS} office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.presentation">'
            "<office:body><office:presentation>" + "".join(f'<draw:page draw:name="p{i + 1}">{p}</draw:page>' for i, p in enumerate(pages))
            + "</office:presentation></office:body></office:document>")


def concat_fodt(patterns: str) -> str:
    """patterns 是逗号分隔的几个 glob，按给出的顺序拼，每个 glob 内按文件名排序。"""
    parts = []
    for path in [f for pattern in patterns.split(",") for f in sorted(REPO.glob(pattern.strip()))]:
        for line in path.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if not line or line.startswith("<!--"):
                continue
            if line.startswith("#"):
                level = min(len(line) - len(line.lstrip("#")), 3)
                parts.append(f'<text:h text:style-name="Heading_20_{level}" text:outline-level="{level}">{escape(line.lstrip("#").strip())}</text:h>')
            else:
                parts.append(f"<text:p>{escape(line)}</text:p>")
    return f'<?xml version="1.0" encoding="UTF-8"?><office:document {ODF_NS} office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text"><office:body><office:text>{"".join(parts)}</office:text></office:body></office:document>'


def sales_csv(rows: int, seed: int) -> str:
    rnd = random.Random(seed)
    regions, products = ["East", "West", "North", "South"], ["Standard", "Pro", "Enterprise"]
    lines = ["Date,Region,Product,Quantity,Unit price,Amount,Returned"]
    for i in range(rows):
        day = dt.date(2026, 1, 1) + dt.timedelta(days=rnd.randrange(0, 180))
        qty, price = rnd.randint(1, 20), rnd.choice([199, 499, 1999])
        lines.append(f"{day.isoformat()},{rnd.choice(regions)},{rnd.choice(products)},{qty},{price},{qty * price},{'Yes' if rnd.random() < 0.15 else 'No'}")
    return "\n".join(lines) + "\n"


def sales_rows(rows: int, seed: int) -> list[list]:
    """和 sales_csv 同一份数据：表头一行，之后每行 [日期, 区域, 产品, 数量, 单价, 金额, 是否退货]。"""
    lines = sales_csv(rows, seed).splitlines()
    out: list[list] = [lines[0].split(",")]
    for line in lines[1:]:
        d, region, product, qty, price, amount, ret = line.split(",")
        out.append([dt.date.fromisoformat(d), region, product, int(qty), int(price), int(amount), ret])
    return out


def col_name(i: int) -> str:
    name = ""
    i += 1
    while i:
        i, r = divmod(i - 1, 26)
        name = chr(65 + r) + name
    return name


def write_xlsx(target: Path, rows: list[list], sheet: str = "Sales"):
    """最小的 xlsx：一个工作表，字符串内联，日期按 yyyy-mm-dd 显示。"""
    epoch = dt.date(1899, 12, 30)
    cells = []
    for r, row in enumerate(rows, start=1):
        cs = []
        for c, v in enumerate(row):
            ref = f"{col_name(c)}{r}"
            if isinstance(v, dt.date):
                cs.append(f'<c r="{ref}" s="1"><v>{(v - epoch).days}</v></c>')
            elif isinstance(v, (int, float)):
                cs.append(f'<c r="{ref}"><v>{v}</v></c>')
            else:
                cs.append(f'<c r="{ref}" t="inlineStr"><is><t>{escape(str(v))}</t></is></c>')
        cells.append(f'<row r="{r}">{"".join(cs)}</row>')
    files = {
        "[Content_Types].xml": '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>',
        "_rels/.rels": '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>',
        "xl/workbook.xml": f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="{escape(sheet)}" sheetId="1" r:id="rId1"/></sheets></workbook>',
        "xl/_rels/workbook.xml.rels": '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>',
        "xl/styles.xml": '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><numFmts count="1"><numFmt numFmtId="164" formatCode="yyyy-mm-dd"/></numFmts><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs></styleSheet>',
        "xl/worksheets/sheet1.xml": f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{"".join(cells)}</sheetData></worksheet>',
    }
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as z:
        for name, text in files.items():
            z.writestr(name, text)


def write_ods(target: Path, rows: list[list], sheet: str = "销售"):
    """最小的 ods：mimetype 不压缩、放在第一个。"""
    def cell(v):
        if isinstance(v, dt.date):
            return f'<table:table-cell office:value-type="date" office:date-value="{v.isoformat()}"><text:p>{v.isoformat()}</text:p></table:table-cell>'
        if isinstance(v, (int, float)):
            return f'<table:table-cell office:value-type="float" office:value="{v}"><text:p>{v}</text:p></table:table-cell>'
        return f'<table:table-cell office:value-type="string"><text:p>{escape(str(v))}</text:p></table:table-cell>'
    body = "".join("<table:table-row>" + "".join(cell(v) for v in row) + "</table:table-row>" for row in rows)
    content = (f'<?xml version="1.0" encoding="UTF-8"?><office:document-content {ODF_NS} office:version="1.3"><office:body><office:spreadsheet>'
               f'<table:table table:name="{escape(sheet)}">{body}</table:table></office:spreadsheet></office:body></office:document-content>')
    manifest = ('<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3">'
                '<manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/>'
                '<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>')
    with zipfile.ZipFile(target, "w") as z:
        z.writestr(zipfile.ZipInfo("mimetype"), "application/vnd.oasis.opendocument.spreadsheet", compress_type=zipfile.ZIP_STORED)
        z.writestr("content.xml", content, compress_type=zipfile.ZIP_DEFLATED)
        z.writestr("META-INF/manifest.xml", manifest, compress_type=zipfile.ZIP_DEFLATED)


def _crc_byte(crc: int, b: int) -> int:
    return ~zlib.crc32(bytes([b]), ~crc & 0xFFFFFFFF) & 0xFFFFFFFF


class ZipCrypto:
    """传统 PKWARE 加密。弱，但所有解压软件都认，够测“带密码的压缩包”。"""

    def __init__(self, password: bytes):
        self.k = [0x12345678, 0x23456789, 0x34567890]
        for b in password:
            self._update(b)

    def _update(self, b: int):
        k0, k1, k2 = self.k
        k0 = _crc_byte(k0, b)
        k1 = ((k1 + (k0 & 0xFF)) * 134775813 + 1) & 0xFFFFFFFF
        k2 = _crc_byte(k2, (k1 >> 24) & 0xFF)
        self.k = [k0, k1, k2]

    def encrypt(self, data: bytes) -> bytes:
        out = bytearray()
        for p in data:
            t = (self.k[2] | 2) & 0xFFFF
            out.append(p ^ (((t * (t ^ 1)) >> 8) & 0xFF))
            self._update(p)
        return bytes(out)


def write_zipcrypto(target: Path, members: list[tuple[str, bytes]], password: str):
    """members 是 (zip 里的名字, 内容)。用 deflate 压缩，名字按 UTF-8 标记。"""
    local, central = bytearray(), bytearray()
    for name, data in members:
        crc = zlib.crc32(data) & 0xFFFFFFFF
        comp = zlib.compressobj(9, zlib.DEFLATED, -15)
        packed = comp.compress(data) + comp.flush()
        crypt = ZipCrypto(password.encode())
        header = bytes(random.getrandbits(8) for _ in range(11)) + bytes([crc >> 24])
        payload = crypt.encrypt(header) + crypt.encrypt(packed)
        fname = name.encode("utf-8")
        flags = 0x1 | 0x800
        offset = len(local)
        local += struct.pack("<IHHHHHIIIHH", 0x04034B50, 20, flags, 8, 0, 0x21, crc, len(payload), len(data), len(fname), 0) + fname + payload
        central += struct.pack("<IHHHHHHIIIHHHHHII", 0x02014B50, 0x031E, 20, flags, 8, 0, 0x21, crc, len(payload), len(data),
                               len(fname), 0, 0, 0, 0, 0o100644 << 16, offset) + fname
    end = struct.pack("<IHHHHIIH", 0x06054B50, 0, 0, len(members), len(members), len(central), len(local), 0)
    target.write_bytes(bytes(local + central + end))


class LegacyNameInfo(zipfile.ZipInfo):
    """文件名按旧编码（例如日文 Windows 的 CP932）写、不带 UTF-8 标志的 zip 成员：老的压缩软件做出来的就是这样。"""

    def __init__(self, name: str, encoding: str):
        super().__init__(name, date_time=(2026, 1, 1, 0, 0, 0))
        self.compress_type = zipfile.ZIP_DEFLATED
        self.legacy_encoding = encoding

    def _encodeFilenameFlags(self):
        return self.filename.encode(self.legacy_encoding), self.flag_bits & ~0x800


def members_of(sources: list[Path]) -> list[tuple[str, bytes]]:
    out = []
    for s in sources:
        if s.is_dir():
            for f in sorted(s.rglob("*")):
                if f.is_file():
                    out.append((f"{s.name}/{f.relative_to(s).as_posix()}", f.read_bytes()))
        else:
            out.append((s.name, s.read_bytes()))
    return out


def write_image_pdf(target: Path, jpegs: list[Path], dpi: int):
    """每页一张 JPEG 的 PDF（像扫描件：没有文字层）。"""
    objs: list[bytes] = []
    pages = []
    for jpg in jpegs:
        data = jpg.read_bytes()
        w, h = jpeg_size(data)
        img_id = len(objs) + 3
        objs.append(b"<< /Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length %d >>\nstream\n" % (w, h, len(data)) + data + b"\nendstream")
        pw, ph = w * 72 / dpi, h * 72 / dpi
        draw = b"q %.2f 0 0 %.2f 0 0 cm /Im0 Do Q" % (pw, ph)
        objs.append(b"<< /Length %d >>\nstream\n" % len(draw) + draw + b"\nendstream")
        objs.append(b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 %.2f %.2f] /Resources << /XObject << /Im0 %d 0 R >> >> /Contents %d 0 R >>" % (pw, ph, img_id, img_id + 1))
        pages.append(img_id + 2)
    head = [b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [%s] /Count %d >>" % (b" ".join(b"%d 0 R" % p for p in pages), len(pages))]
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, body in enumerate(head + objs, start=1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(offsets) + 1)
    out += b"".join(b"%010d 00000 n \n" % o for o in offsets)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(offsets) + 1, xref)
    target.write_bytes(bytes(out))


def jpeg_size(data: bytes) -> tuple[int, int]:
    i = 2
    while i < len(data):
        if data[i] != 0xFF:
            i += 1
            continue
        marker = data[i + 1]
        if marker in (0xC0, 0xC1, 0xC2):
            h, w = struct.unpack(">HH", data[i + 5:i + 9])
            return w, h
        i += 2 + struct.unpack(">H", data[i + 2:i + 4])[0]
    raise ValueError("不是 JPEG")


def build_one(source: str, entry: dict, target: Path, out: Path, real: Path | None, built: dict[str, Path]) -> tuple[bool, str]:
    kind, _, arg = source.partition(":")
    if kind == "manual":
        return False, "人工准备"
    target.parent.mkdir(parents=True, exist_ok=True)
    if kind == "gen" and arg in ("sales-xlsx", "sales-ods"):
        rows = sales_rows(int(entry.get("rows", 30)), int(entry.get("seed", 1)))
        (write_xlsx if arg == "sales-xlsx" else write_ods)(target, rows)
        return True, "生成"
    if kind in ("pdfpass", "scanpdf", "zipcrypto"):
        sources = [built.get(x) or out / x for x in arg.split(",")]
        missing = [x for x in sources if not x.exists()]
        if missing:
            return False, f"源样本 {missing[0].relative_to(out)} 还没有"
        if kind == "zipcrypto":
            write_zipcrypto(target, members_of(sources), entry["password"])
            return True, "ZipCrypto 加密打包"
        if kind == "pdfpass":
            opts = json.dumps({"EncryptFile": {"type": "boolean", "value": "true"},
                               "DocumentOpenPassword": {"type": "string", "value": entry["password"]}})
            with tempfile.TemporaryDirectory() as tmp:
                renamed = Path(tmp) / f"{target.stem}{sources[0].suffix}"
                shutil.copy2(sources[0], renamed)
                return soffice_convert(renamed, target, f"pdf:writer_pdf_Export:{opts}")
        if not shutil.which("pdftoppm"):
            return False, "没有 pdftoppm（poppler-utils）"
        dpi = int(entry.get("dpi", 110))
        with tempfile.TemporaryDirectory() as tmp:
            r = subprocess.run(["pdftoppm", "-jpeg", "-r", str(dpi), str(sources[0]), f"{tmp}/p"], capture_output=True, text=True)
            pages = sorted(Path(tmp).glob("p*.jpg"))
            if r.returncode != 0 or not pages:
                return False, (r.stderr.strip()[:200] or "pdftoppm 失败")
            write_image_pdf(target, pages, dpi)
        return True, f"渲染成图片（{len(pages)} 页）"
    if kind == "gen" and (arg in ("text", "sales", "concat-pdf") or arg[:7] in ("report-", "slides-")):
        if arg == "text":
            target.write_text(entry["content"], encoding="utf-8")
            return True, "生成"
        if arg == "sales":
            target.write_text(sales_csv(int(entry.get("rows", 30)), int(entry.get("seed", 1))), encoding="utf-8")
            return True, "生成"
        if not shutil.which("ffmpeg") and arg != "concat-pdf":
            return False, "没有 ffmpeg（生成文档里的图片要用）"
        with tempfile.TemporaryDirectory() as tmp:
            what, _, lang = arg.partition("-")
            if what == "report":
                src, text = Path(tmp) / f"{arg}.fodt", report_fodt(lang)
            elif what == "slides":
                src, text = Path(tmp) / f"{arg}.fodp", slides_fodp(lang)
            else:
                src, text = Path(tmp) / f"{target.stem}.fodt", concat_fodt(entry["glob"])
            src.write_text(text, encoding="utf-8")
            if target.suffix in (".fodt", ".fodp"):
                shutil.copy2(src, target)
                return True, "生成"
            fixed = Path(tmp) / f"{target.stem}{src.suffix}"
            src.rename(fixed)
            return soffice_convert(fixed, target)
    if kind == "truncate":
        src = built.get(arg) or out / arg
        if not src.exists():
            return False, f"源样本 {arg} 还没有"
        data = src.read_bytes()
        target.write_bytes(data[: max(1, len(data) // 2)])
        return True, "截断"
    if kind == "7z":
        sources = [out / s for s in arg.split(",")]
        missing = [x for x in sources if not x.exists()]
        if missing:
            return False, f"源样本 {missing[0].relative_to(out)} 还没有"
        exe = shutil.which("7z") or shutil.which("7za") or shutil.which("7zz")
        if not exe:
            bsdtar = shutil.which("bsdtar")
            if bsdtar and entry.get("format", "7z") == "7z" and not entry.get("password"):
                r = subprocess.run([bsdtar, "--format", "7zip", "-cf", str(target), "-C", str(sources[0].parent), *[x.name for x in sources]],
                                   capture_output=True, text=True)
                return r.returncode == 0, (r.stderr.strip()[:200] or "bsdtar 打包 7z")
            return False, "没有 7z（p7zip / 7-Zip）"
        cmd = [exe, "a", f"-t{entry.get('format', '7z')}", str(target)]
        if entry.get("password"):
            cmd.append(f"-p{entry['password']}")
        r = subprocess.run(cmd + [str(x) for x in sources], capture_output=True, text=True)
        return r.returncode == 0, (r.stderr.strip()[:200] or "7z 打包")
    return build_basic(source, entry, target, out, real, built)


def build_entry(entry: dict, out: Path, real: Path | None, built: dict[str, Path]) -> tuple[bool, str]:
    target = out / entry["path"]
    if target.exists() and (target.is_file() or any(target.iterdir())):
        return True, "已存在"
    good, how = build_one(entry.get("source", "manual"), entry, target, out, real, built)
    if not good and entry.get("fallback"):
        good2, how2 = build_one(entry["fallback"], entry, target, out, real, built)
        return good2, (f"{how2}（{how}，改用替代）" if good2 else f"{how}；替代也不行：{how2}")
    return good, how


def build_basic(source: str, entry: dict, target: Path, out: Path, real: Path | None, built: dict[str, Path]) -> tuple[bool, str]:
    kind, _, arg = source.partition(":")
    if kind == "repo":
        src = REPO / arg
        if not src.exists():
            return False, f"仓库里没有 {arg}"
        if src.is_dir():
            shutil.copytree(src, target)
        else:
            shutil.copy2(src, target)
        return True, "复制自仓库"
    if kind == "real":
        if not real:
            return False, "要 --real 指定真实素材目录"
        src = real / arg
        if not src.exists():
            return False, f"真实素材目录里没有 {arg}"
        shutil.copytree(src, target) if src.is_dir() else shutil.copy2(src, target)
        return True, "复制自真实素材"
    if kind == "gen":
        if arg == "random":
            write_random(target, int(entry["bytes"]))
        elif arg == "smallfiles":
            count, total = int(entry["count"]), int(entry["bytes"])
            each = max(1, total // count)
            for i in range(count):
                sub = target / f"d{i // 500:02d}"
                write_random(sub / f"f{i:05d}.bin", each)
        elif arg == "deep":
            d = target
            for i in range(int(entry["levels"])):
                d = d / f"level{i + 1:02d}"
            d.mkdir(parents=True, exist_ok=True)
            (d / "bottom.txt").write_text("最底层的文件\n", encoding="utf-8")
        elif arg == "names":
            target.mkdir(parents=True, exist_ok=True)
            for name in ODD_NAMES:
                try:
                    (target / name).write_text(f"{name}\n", encoding="utf-8")
                except OSError as e:
                    print(f"  跳过 {name}：{e}", file=sys.stderr)
        else:
            return False, f"不认识的生成方式 {arg}"
        return True, "生成"
    if kind == "ffmpeg":
        if not shutil.which("ffmpeg"):
            return False, "没有 ffmpeg"
        cmd = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", *arg.replace("{out}", str(target)).split()]
        r = subprocess.run(cmd, capture_output=True, text=True)
        return (r.returncode == 0 and target.exists()), (r.stderr.strip()[:200] or "ffmpeg 生成")
    if kind == "soffice":
        src = built.get(arg) or out / arg
        if not src.exists():
            return False, f"源样本 {arg} 还没有"
        if src.stem != target.stem:
            with tempfile.TemporaryDirectory() as tmp:
                renamed = Path(tmp) / f"{target.stem}{src.suffix}"
                shutil.copy2(src, renamed)
                return soffice_convert(renamed, target)
        return soffice_convert(src, target)
    if kind in ("zip", "targz"):
        sources = [out / s for s in arg.split(",")]
        missing = [s for s in sources if not s.exists()]
        if missing:
            return False, f"源样本 {missing[0].relative_to(out)} 还没有"
        if kind == "zip" and entry.get("encoding"):
            with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as z:
                for name, data in members_of(sources):
                    z.writestr(LegacyNameInfo(name, entry["encoding"]), data)
        elif kind == "zip":
            with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as z:
                for s in sources:
                    if s.is_dir():
                        for f in sorted(s.rglob("*")):
                            z.write(f, f"{s.name}/{f.relative_to(s)}")
                    else:
                        z.write(s, s.name)
        else:
            with tarfile.open(target, "w:gz") as t:
                for s in sources:
                    t.add(s, s.name)
        return True, f"打包 {kind}"
    return False, f"不认识的来源 {source}"


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--out", default=str(HERE / "data"))
    p.add_argument("--real", help="真实素材目录：iPhone 实拍、扫描件、真实文档等")
    p.add_argument("--only", action="append", help="只准备这些样本集，例如 S-DOC")
    p.add_argument("--skip-big", action="store_true", help="不生成 S-BIG（几 GB）")
    args = p.parse_args(argv)
    out = Path(args.out).resolve()
    real = Path(args.real).resolve() if args.real else None
    manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    built: dict[str, Path] = {}
    ok = bad = 0
    # 依赖别的样本的（转换、打包）等源样本做好：一轮做不了的下一轮再试
    pending = [e for e in manifest["files"]
               if not (args.only and e["set"] not in args.only) and not (args.skip_big and e["set"] == "S-BIG")]
    failed: dict[str, tuple[dict, str]] = {}
    how_built: dict[str, str] = {}
    while pending:
        waiting = []
        for entry in pending:
            good, how = build_entry(entry, out, real, built)
            if good:
                if how != "已存在":
                    how_built[entry["path"]] = how
                ok += 1
                built[entry["path"]] = out / entry["path"]
                failed.pop(entry["path"], None)
            else:
                failed[entry["path"]] = (entry, how)
                if "还没有" in how:
                    waiting.append(entry)
        if len(waiting) == len(pending):
            break
        pending = waiting
    for path, (entry, how) in failed.items():
        bad += 1
        print(f"缺 {path}：{how}（{entry.get('what', '')}）")
    # 记下每个样本是怎么来的：真实素材用了替代品的，rtp.py samples 会提醒（替代品只够调试，不能作发布结论）
    record_file = out / "BUILD.json"
    record = json.loads(record_file.read_text(encoding="utf-8")) if record_file.exists() else {}
    record.update(how_built)
    out.mkdir(parents=True, exist_ok=True)
    record_file.write_text(json.dumps(record, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"准备好 {ok} 项，缺 {bad} 项 → {out}")
    return 0 if not bad else 1


if __name__ == "__main__":
    sys.exit(main())
