"""Render foundations.md with ReportLab 4.4.10. Run from any directory."""
from html import escape
from pathlib import Path
import re

from reportlab.lib.colors import HexColor
from reportlab.lib.styles import ParagraphStyle
from reportlab.pdfgen.canvas import Canvas
from reportlab.platypus import Paragraph

root = Path(__file__).resolve().parents[1]
output = root / "output/pdf/foundations.pdf"
output.parent.mkdir(parents=True, exist_ok=True)
doc = Canvas(str(output), pagesize=(612, 792), invariant=True)
doc.setTitle("Raspel 0.2 | Disclosure as a computational resource")
doc.setAuthor("Raspel research draft")
ink, teal, grey = "#142940", "#006D66", "#526478"


def label(x, y, content, face="Helvetica", size=10, color=ink):
    doc.setFillColor(HexColor(color))
    doc.setFont(face, size)
    doc.drawString(x, y, content)


def paragraph(y, content, face, size, leading, color):
    item = Paragraph(content, ParagraphStyle("p", fontName=face, fontSize=size,
                                            leading=leading, textColor=HexColor(color)))
    _, height = item.wrap(500, 760)
    item.drawOn(doc, 56, y - height)
    return y - height


def page(number, section):
    title, *blocks = section.strip().split("\n\n")
    doc.bookmarkPage(str(number))
    doc.addOutlineEntry(title, str(number))
    label(56, 746, "RASPEL     /     FOUNDATIONS     /     " + ("CORE" if number <= 6 else "HISTORY AND OBSERVERS"), "Helvetica-Bold", 9, teal)
    label(487, 746, "DRAFT   0.2", "Helvetica-Bold", 9, grey)
    doc.setStrokeColor(HexColor("#BCCDCB"))
    doc.line(56, 732, 556, 732)
    doc.line(56, 55, 556, 55)
    label(56, 35, "Disclosure as a computational resource", size=9, color=grey)
    label(523, 35, f"{number:02d} / {len(sections):02d}", "Helvetica-Bold", 9, teal)
    y = paragraph(711, title, "Times-Bold", 29, 32, ink) - 17
    for index, block in enumerate(blocks):
        if block.startswith("    "):
            lines = block.splitlines()
            height = 16 * len(lines) + 20
            doc.setFillColor(HexColor("#E9F5F1"))
            doc.roundRect(56, y-height, 500, height, 5, fill=1, stroke=0)
            for i, line in enumerate(lines):
                label(71, y-21-i*16, line[4:], "Courier-Bold", 10.6, teal)
            y -= height + 14
        elif block.startswith("## "):
            y = paragraph(y-6, block[3:], "Helvetica-Bold", 14, 17, teal) - 6
        elif block.startswith("["):
            num, text, url = re.fullmatch(r"(\[\d+\]) \[(.+)\]\((.+)\)", block).groups()
            label(56, y-9, num, "Helvetica-Bold", 9, teal)
            label(77, y-9, text, "Helvetica", 9.6, teal)
            doc.linkURL(url, (56, y-12, 556, y+2), relative=0)
            y -= 17
        elif index == 0:
            y = paragraph(y, escape(block), "Times-Roman", 15, 19, ink) - 12
        else:
            y = paragraph(y, escape(block), "Times-Roman", 12.5, 16, ink) - 11
    print(f"Page {number}, final baseline {y:.0f}")
    if y < 55:
        raise ValueError("page overflow")
    doc.showPage()


source = (root / "paper/foundations.md").read_text(encoding="utf-8")
sections = re.split(r"^# ", source, flags=re.M)[1:]
for i, part in enumerate(sections, 1):
    page(i, part)
doc.save()
