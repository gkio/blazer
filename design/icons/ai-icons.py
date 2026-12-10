#!/usr/bin/env python3
"""Draws the AI icons in the bundled icons' material and renders them.

Each icon is a glossy tile (gradient, top gloss, lit rim, floor glow) with
bevelled glyphs on it, written as design/icons/<name>.svg and rendered to a
256 px PNG in the app's resources through headless Chrome.

Run: python3 design/icons/ai-icons.py
"""
import math
import pathlib
import subprocess
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
OUT = HERE.parent.parent / "app/Sources/Blazer/Resources/Icons"
CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
TILE = "M285 100h454c118 0 185 67 185 185v454c0 118-67 185-185 185H285c-118 0-185-67-185-185V285c0-118 67-185 185-185Z"


# Shapes -------------------------------------------------------------------

def spark(cx, cy, r, fill="url(#white)"):
    k = r * .13
    return (f'<path fill="{fill}" d="M{cx} {cy-r}C{cx+k} {cy-k} {cx+k} {cy-k} {cx+r} {cy}C{cx+k} {cy+k} {cx+k} {cy+k} {cx} {cy+r}'
            f'C{cx-k} {cy+k} {cx-k} {cy+k} {cx-r} {cy}C{cx-k} {cy-k} {cx-k} {cy-k} {cx} {cy-r}Z" stroke="{fill}" stroke-width="{r*.07}" stroke-linejoin="round"/>')


def bar(x, y, w, h=46, fill="url(#ink)", opacity=1):
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{h/2}" fill="{fill}" opacity="{opacity}"/>'


def card(x, y, w, h, r=64, fill="url(#paper)"):
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" fill="{fill}"/>'


def bubble(x, y, w, h, fill="url(#paper)", r=120):
    """A speech bubble, tail included, as one outline."""
    right, bottom = x + w, y + h
    return (f'<path fill="{fill}" d="M{x+r} {y}H{right-r}A{r} {r} 0 0 1 {right} {y+r}V{bottom-r}A{r} {r} 0 0 1 {right-r} {bottom}'
            f'H{x+w*.42}Q{x+w*.30} {bottom+84} {x+w*.15} {bottom+94}Q{x+w*.22} {bottom+50} {x+w*.2} {bottom-2}'
            f'A{r} {r} 0 0 1 {x} {bottom-r}V{y+r}A{r} {r} 0 0 1 {x+r} {y}Z"/>')


def gear(cx, cy, outer, inner, teeth, hole, fill="url(#steel)"):
    points = []
    for i in range(teeth):
        a = 2 * math.pi * i / teeth
        half = math.pi / teeth
        for radius, offset in ((inner, -half * .62), (outer, -half * .40), (outer, half * .40), (inner, half * .62)):
            points.append((cx + radius * math.cos(a + offset), cy + radius * math.sin(a + offset)))
    d = "M" + "L".join(f"{x:.1f} {y:.1f}" for x, y in points) + "Z"
    d += f"M{cx+hole} {cy}A{hole} {hole} 0 1 0 {cx-hole} {cy}A{hole} {hole} 0 1 0 {cx+hole} {cy}Z"
    return f'<path fill="{fill}" fill-rule="evenodd" stroke="{fill}" stroke-width="22" stroke-linejoin="round" d="{d}"/>'


def stroke(d, width=56, color="url(#white)"):
    return f'<path d="{d}" fill="none" stroke="{color}" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"/>'


def glyph(*parts):
    """Parts lit and lifted together, as one object."""
    return f'<g filter="url(#lift)">{"".join(parts)}</g>'


# Tile ---------------------------------------------------------------------

def tile(top, bottom, glow, ink, content):
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" color-interpolation-filters="sRGB">
<defs>
<linearGradient id="base" x1=".2" y1="0" x2=".7" y2="1"><stop stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient>
<radialGradient id="glow" cx=".78" cy=".98" r=".75"><stop stop-color="{glow}" stop-opacity=".85"/><stop offset="1" stop-color="{glow}" stop-opacity="0"/></radialGradient>
<linearGradient id="gloss" x1="0" y1="0" x2=".15" y2="1"><stop stop-color="#fff" stop-opacity=".46"/><stop offset="1" stop-color="#fff" stop-opacity=".03"/></linearGradient>
<linearGradient id="rim" x1=".2" y1="0" x2=".6" y2="1"><stop stop-color="#fff" stop-opacity=".9"/><stop offset=".35" stop-color="#fff" stop-opacity=".15"/><stop offset=".8" stop-color="#fff" stop-opacity=".08"/><stop offset="1" stop-color="#fff" stop-opacity=".5"/></linearGradient>
<linearGradient id="white" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#fff"/><stop offset="1" stop-color="#e3e0fb"/></linearGradient>
<linearGradient id="paper" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#fffefb"/><stop offset="1" stop-color="#e9e6f4"/></linearGradient>
<linearGradient id="gold" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#ffe98a"/><stop offset="1" stop-color="#ffab1f"/></linearGradient>
<linearGradient id="steel" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#fbfcff"/><stop offset="1" stop-color="#a9b4cc"/></linearGradient>
<linearGradient id="ink" x1="0" y1="0" x2="0" y2="1"><stop stop-color="{ink}"/><stop offset="1" stop-color="{ink}" stop-opacity=".82"/></linearGradient>
<clipPath id="shape"><path d="{TILE}"/></clipPath>
<filter id="ground" x="0" y="0" width="1024" height="1024" filterUnits="userSpaceOnUse"><feGaussianBlur in="SourceAlpha" stdDeviation="22"/><feOffset dy="16"/><feComponentTransfer><feFuncA type="linear" slope=".3"/></feComponentTransfer><feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge></filter>
<filter id="lift" x="0" y="0" width="1024" height="1024" filterUnits="userSpaceOnUse">
 <feGaussianBlur in="SourceAlpha" stdDeviation="17" result="soft"/><feOffset in="soft" dy="20" result="drop"/><feFlood flood-color="{bottom}" flood-opacity=".75"/><feComposite in2="drop" operator="in" result="shadow"/>
 <feOffset in="SourceAlpha" dy="-11" result="up"/><feGaussianBlur in="up" stdDeviation="9" result="upsoft"/><feComposite in="SourceAlpha" in2="upsoft" operator="out" result="edge"/><feFlood flood-color="{bottom}" flood-opacity=".42"/><feComposite in2="edge" operator="in" result="shade"/>
 <feGaussianBlur in="SourceAlpha" stdDeviation="7" result="height"/><feSpecularLighting in="height" surfaceScale="6" specularConstant=".7" specularExponent="26" lighting-color="#fff" result="light"><feDistantLight azimuth="240" elevation="52"/></feSpecularLighting><feComposite in="light" in2="SourceAlpha" operator="in" result="shine"/>
 <feMerge><feMergeNode in="shadow"/><feMergeNode in="SourceGraphic"/><feMergeNode in="shade"/><feMergeNode in="shine"/></feMerge></filter>
</defs>
<path filter="url(#ground)" fill="url(#base)" d="{TILE}"/>
<g clip-path="url(#shape)"><rect width="1024" height="1024" fill="url(#glow)"/><path fill="url(#gloss)" d="M60 60H964V250C760 250 560 330 400 400S160 470 60 470Z"/></g>
{content}
<path d="{TILE}" fill="none" stroke="url(#rim)" stroke-width="10" transform="translate(5.1 5.1) scale(.99)"/>
</svg>
'''


PURPLE = ("#b77bff", "#5230d8", "#ff8fe6", "#6a45e6")
ICONS = {
    # The pair: Twin spark.
    "quick-ai": tile(*PURPLE, glyph(spark(478, 540, 268)) + glyph(spark(738, 300, 104, "url(#gold)"))),
    "ai-chat": tile(*PURPLE, glyph(bubble(222, 262, 580, 404)) + glyph(spark(488, 464, 138, "url(#ink)"), spark(668, 366, 54, "url(#gold)"))),
    # AI Commands without an icon of their own.
    "ai-command": tile(*PURPLE, glyph(card(226, 330, 572, 420)) + bar(300, 530, 424) + bar(300, 628, 270, opacity=.55)
                       + glyph(spark(370, 338, 150, "url(#gold)"))),
    "ai-explain": tile("#6fb7ff", "#2b4fe0", "#a98bff", "#2f5be8",
                       glyph(bubble(222, 250, 580, 416))
                       + '<text x="512" y="576" font-family="SF Pro Rounded,Arial Rounded MT Bold,-apple-system,sans-serif" font-weight="800" font-size="330" text-anchor="middle" fill="url(#ink)">Я</text>'
                       + glyph(spark(776, 268, 96, "url(#gold)"))),
    "ai-tldr": tile("#4fe3cf", "#0a7f95", "#8affc9", "#0d8a9c",
                    glyph(card(252, 228, 520, 568)) + bar(326, 318, 372, opacity=.35) + bar(326, 398, 372, opacity=.35) + bar(326, 478, 300, opacity=.35)
                    + glyph(f'<rect x="290" y="594" width="444" height="116" rx="58" fill="url(#gold)"/>') + bar(344, 632, 250, 40, "#a85b00", .75)),
    "ai-grammar": tile("#7fe37f", "#128a4a", "#d6ff8a", "#1c9a55",
                       glyph(card(222, 270, 500, 470)) + bar(296, 362, 352, opacity=.5) + bar(296, 456, 270, opacity=.5) + bar(296, 550, 190, opacity=.5)
                       + glyph('<circle cx="690" cy="656" r="158" fill="url(#gold)"/>') + stroke("M616 660l52 54 100-114", 46, "#fff")),
    "ai-summarize": tile("#8c9bff", "#3a2fc4", "#7fd0ff", "#4a43d6",
                         glyph(card(222, 238, 580, 548))
                         + "".join(f'<circle cx="326" cy="{y}" r="36" fill="url(#gold)"/>' + bar(400, y - 24, w, 48, opacity=o) for y, w, o in ((372, 316, 1), (512, 258, .75), (652, 290, .75)))),
    "ai-meeting": tile("#ff9a8b", "#e0304f", "#ffd08a", "#e23b53",
                       glyph(card(226, 262, 520, 500, 76))
                       + '<path d="M226 400V338a76 76 0 0 1 76-76h368a76 76 0 0 1 76 76v62Z" fill="url(#ink)"/>'
                       + glyph('<rect x="338" y="206" width="44" height="116" rx="22" fill="url(#steel)"/><rect x="590" y="206" width="44" height="116" rx="22" fill="url(#steel)"/>')
                       + "".join(f'<rect x="{x}" y="{y}" width="74" height="66" rx="20" fill="url(#ink)" opacity=".28"/>' for y in (470, 574) for x in (296, 408, 520))
                       + glyph('<circle cx="700" cy="670" r="150" fill="url(#gold)"/>') + stroke("M700 590v84l58 38", 34, "#7a3b00")),
    "ai-page": tile("#7fd4ff", "#1673d8", "#b6a0ff", "#1b78da",
                    glyph(card(206, 250, 570, 470, 70))
                    + '<path d="M206 356v-36a70 70 0 0 1 70-70h430a70 70 0 0 1 70 70v36Z" fill="url(#ink)"/>'
                    + '<g fill="#fff"><circle cx="272" cy="304" r="19" opacity=".95"/><circle cx="330" cy="304" r="19" opacity=".7"/><circle cx="388" cy="304" r="19" opacity=".5"/></g>'
                    + bar(276, 426, 330, opacity=.4) + bar(276, 510, 250, opacity=.4) + bar(276, 594, 180, opacity=.4)
                    + glyph(stroke("M712 706l92 92", 64, "url(#gold)"), '<circle cx="626" cy="620" r="122" fill="#dff3ff" stroke="url(#gold)" stroke-width="46"/>')
                    + spark(626, 620, 66, "url(#ink)")),
    "ai-memory": tile("#ff86c6", "#b81f84", "#ffc58a", "#cf3b97",
                      glyph('<path fill="#ffd3e8" d="M300 250h400a60 60 0 0 1 60 60v430a60 60 0 0 1-60 60H300a56 56 0 0 1-56-56V306a56 56 0 0 1 56-56Z"/>')
                      + glyph(card(300, 226, 470, 534, 58))
                      + '<rect x="356" y="226" width="12" height="534" fill="url(#ink)" opacity=".22"/>'
                      + glyph('<path fill="url(#gold)" d="M636 206h84v232l-42-40-42 40Z" stroke="url(#gold)" stroke-width="10" stroke-linejoin="round"/>')
                      + '<path fill="url(#ink)" d="M548 664C470 606 432 566 432 518a62 62 0 0 1 116-32 62 62 0 0 1 116 32c0 48-38 88-116 146Z"/>'),
    "ai-rules": tile("#8795b5", "#27304d", "#7aa5ff", "#3a466b",
                     glyph(gear(488, 536, 286, 222, 8, 104)) + glyph('<path fill="url(#gold)" d="M748 176 622 388h92l-40 178 160-246h-100l42-144Z" stroke="url(#gold)" stroke-width="18" stroke-linejoin="round"/>')),
    "ai-reply": tile("#69c8ff", "#1f5fe6", "#8affea", "#2667ea",
                     glyph(bubble(212, 250, 600, 416)) + stroke("M452 366 350 462l102 96M356 462h196q116 0 116 112", 58, "url(#ink)")
                     + glyph(spark(782, 270, 92, "url(#gold)"))),
}


def main():
    for name, svg in ICONS.items():
        source = HERE / f"{name}.svg"
        source.write_text(svg)
        with tempfile.TemporaryDirectory() as folder:
            page = pathlib.Path(folder) / "icon.html"
            page.write_text(f'<body style="margin:0"><img src="{source.as_uri()}" width="256" height="256">')
            subprocess.run([CHROME, "--headless=new", "--hide-scrollbars", "--allow-file-access-from-files", "--default-background-color=00000000",
                            "--window-size=256,256", f"--screenshot={OUT / (name + '.png')}", page.as_uri()], check=True, capture_output=True)
        print(name)


if __name__ == "__main__":
    main()
