"""Logo Plume. Tout dérive de R (rayon des deux cercles) et de φ.
Amande : intersection de deux cercles de rayon R dont les centres sont à ±d de l'axe.
  k = d/R. Vesica classique : k = 1/2 (rapport √3). Amande d'or : longueur/largeur = φ², soit k = (φ⁴-1)/(φ⁴+1).
Barbes : capsules en chevron, inclinées de β vers la pointe, bout arrondi tangent à l'amande (marge t/2).
"""
import math, sys

PHI = (1 + 5 ** 0.5) / 2
K_GOLD = (PHI ** 4 - 1) / (PHI ** 4 + 1)

def geometry(R=300.0, k=K_GOLD, n=9, beta=28.0, mod=None, gap_ratio=None, quill_ratio=None, dot=True):
    d = k * R
    h = math.sqrt(R * R - d * d)          # demi-longueur
    w = R - d                             # demi-largeur
    usable = 2 * h * 0.80
    gr = (1 / PHI) if gap_ratio is None else gap_ratio
    t = usable / (n + (n - 1) * gr)       # épaisseur d'une barbe
    g = t * gr                            # intervalle = t/φ
    r = g / 2                             # demi-vide central (rachis en creux)
    p = t + g
    b = math.radians(beta)
    segs = []                             # (x0, y0, x1, y1) repère local : x en travers, y vers la pointe
    for i in range(n):
        s = (i - (n - 1) / 2) * p - t * math.tan(b) * 0.5
        m = mod[i] if mod else 1.0
        for side in (-1, 1):
            x0, y0 = side * (r + t / 2), s
            # longueur ℓ telle que (|x|+d)² + y² = (R - t/2)² : bout arrondi tangent au bord de l'amande
            ux, uy = side * math.cos(b), math.sin(b)
            Rm = R - t / 2
            # (|x0| + ℓ cos b + d)² + (y0 + ℓ sin b)² = Rm²
            A = 1.0
            B = 2 * ((abs(x0) + d) * math.cos(b) + y0 * math.sin(b))
            C = (abs(x0) + d) ** 2 + y0 ** 2 - Rm ** 2
            disc = B * B - 4 * A * C
            if disc <= 0 or C >= 0:
                continue
            ell = (-B + math.sqrt(disc)) / 2
            ell *= m
            if ell < t * 0.35:
                continue
            segs.append((x0, y0, x0 + ux * ell, y0 + uy * ell))
    # calame : prolonge le vide central sous l'amande ; longueur = demi-longueur / φ
    ys = [min(a[1], a[3]) for a in segs]
    bottom = min(ys) - t / 2
    q = h / PHI if quill_ratio is None else h * quill_ratio
    quill = (bottom - g, bottom - g - q, g * 0.55)   # (y haut, y bas, demi-largeur en haut)
    dot_c = (0.0, quill[1] - g - t * 0.5, t * 0.5) if dot else None
    return dict(R=R, d=d, h=h, w=w, t=t, g=g, r=r, p=p, segs=segs, quill=quill, dot=dot_c, beta=beta, n=n, k=k)

def to_screen(G, tilt, scale=1.0, cx=512.0, cy=512.0, center=True, lift=0.0):
    a = math.radians(tilt)
    def rot(x, y):
        return x * math.cos(a) + y * math.sin(a), -(-x * math.sin(a) + y * math.cos(a))
    pts = []
    for x0, y0, x1, y1 in G["segs"]:
        pts += [rot(x0, y0), rot(x1, y1)]
    qt, qb, qw = G["quill"]
    pts += [rot(0, qb)]
    if G["dot"]:
        pts += [rot(0, G["dot"][1] - G["dot"][2])]
    pad = G["t"] / 2
    xs, ys = [p[0] for p in pts], [p[1] for p in pts]
    bx, by = (min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2
    ox, oy = (cx - bx * scale, cy - by * scale - lift) if center else (cx, cy)
    def T(x, y):
        X, Y = rot(x, y)
        return ox + X * scale, oy + Y * scale
    return T, (max(xs) - min(xs) + 2 * pad) * scale, (max(ys) - min(ys) + 2 * pad) * scale

def svg_mark(G, T, scale, ivory="url(#iv)", accent="#F2B45A", construction=False):
    t = G["t"] * scale
    out = []
    for x0, y0, x1, y1 in G["segs"]:
        (X0, Y0), (X1, Y1) = T(x0, y0), T(x1, y1)
        out.append(f'<line x1="{X0:.2f}" y1="{Y0:.2f}" x2="{X1:.2f}" y2="{Y1:.2f}" stroke="{ivory}" stroke-width="{t:.2f}" stroke-linecap="round"/>')
    qt, qb, qw = G["quill"]
    pts = [T(-qw, qt), T(qw, qt), T(0.1 * qw, qb), T(-0.1 * qw, qb)]
    out.append('<path d="M ' + " L ".join(f"{x:.2f} {y:.2f}" for x, y in pts) + ' Z" fill="' + ivory + '"/>')
    if G["dot"]:
        dx, dy = T(0, G["dot"][1])
        out.append(f'<circle cx="{dx:.2f}" cy="{dy:.2f}" r="{G["dot"][2] * scale:.2f}" fill="{accent}"/>')
    if construction:
        for side in (-1, 1):
            X, Y = T(side * G["d"], 0)
            out.append(f'<circle cx="{X:.2f}" cy="{Y:.2f}" r="{G["R"] * scale:.2f}" fill="none" stroke="#5EC8FF" stroke-width="1.4" stroke-dasharray="7 6"/>')
            out.append(f'<circle cx="{X:.2f}" cy="{Y:.2f}" r="4" fill="#5EC8FF"/>')
        A1, A2 = T(0, G["h"] + 60), T(0, G["dot"][1] - 60 if G["dot"] else G["quill"][1] - 60)
        out.append(f'<line x1="{A1[0]:.1f}" y1="{A1[1]:.1f}" x2="{A2[0]:.1f}" y2="{A2[1]:.1f}" stroke="#FF6FA8" stroke-width="1.4" stroke-dasharray="10 6"/>')
    return out

DEFS = '''<defs>
  <radialGradient id="bg" cx="50%" cy="22%" r="90%" gradientUnits="objectBoundingBox"><stop offset="0" stop-color="{bg0}"/><stop offset="1" stop-color="{bg1}"/></radialGradient>
  <linearGradient id="iv" gradientUnits="userSpaceOnUse" x1="0" y1="170" x2="0" y2="860"><stop offset="0" stop-color="#FCF8F2"/><stop offset="1" stop-color="#E6DACA"/></linearGradient>
  <linearGradient id="sheen" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FFFFFF" stop-opacity="0.09"/><stop offset="0.45" stop-color="#FFFFFF" stop-opacity="0"/></linearGradient>
</defs>'''

# Fond de l'icône : encre neutre (graphite), plus claire en haut. L'ancien fond prune a été retiré le 03/12/2026 :
# aucun violet ni dégradé de couleur dans Plume, icône comprise.
INK = ("#2D2C2E", "#121113")

def icon_svg(mark_els, bg=INK, size=1024):
    base = ('<rect x="100" y="100" width="824" height="824" rx="185" fill="url(#bg)"/>'
            '<rect x="100" y="100" width="824" height="824" rx="185" fill="url(#sheen)"/>'
            '<rect x="100.5" y="100.5" width="823" height="823" rx="184.5" fill="none" stroke="#FFFFFF" stroke-opacity="0.07"/>')
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 1024 1024">'
            + DEFS.format(bg0=bg[0], bg1=bg[1]) + base + "".join(mark_els) + "</svg>")

def build(target_h=600.0, tilt=42.0, **kw):
    G = geometry(**kw)
    T0, w0, h0 = to_screen(G, tilt)
    # mise à l'échelle : la marque tient dans un carré de target_h (diagonale comprise)
    scale = target_h / max(w0, h0)
    T, w, h = to_screen(G, tilt, scale=scale)
    return G, T, scale

def export(outdir):
    """Exporte les SVG de référence : icône complète (11 barbes, ≥ 64 px), icône simplifiée (7 barbes, 16 et 32 px)."""
    G, T, sc = build(n=11, beta=30, k=0.5, target_h=640)
    open(f"{outdir}/icon-full.svg", "w").write(icon_svg(svg_mark(G, T, sc)))
    G, T, sc = build(n=7, beta=32, k=0.5, target_h=660)
    open(f"{outdir}/icon-small.svg", "w").write(icon_svg(svg_mark(G, T, sc)))


if __name__ == "__main__":
    export(sys.argv[1])
