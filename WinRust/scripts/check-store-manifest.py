import os, sys, glob, re

CATEGORIES = {"Apps","Themes","Wallpapers","Mods","Tools","Games","Fun","Productivity"}

# Mirrors Manifest::parse and validate in common/src/store/mod.rs: CI must accept exactly what the Store accepts.
STRINGS = ("name", "description", "category", "version", "download", "sha256", "icon", "video")
ARRAYS = ("screenshots", "permissions")

def parse_string(value):
    v = value.strip()
    if len(v) < 2 or not (v.startswith('"') and v.endswith('"')):
        raise ValueError(f"expected a quoted string, got: {v}")
    escapes = {"n": "\n", "t": "\t", '"': '"', "\\": "\\"}
    return re.sub(r"\\(.)", lambda e: escapes.get(e[1], e[0]), v[1:-1], flags=re.S)

def parse_array(value):
    if not (value.startswith("[") and value.endswith("]")):
        raise ValueError(f"expected an array, got: {value}")
    # split on commas that are outside quotes; a backslash keeps the next character as it is
    items, cur, in_str = [], "", False
    for tok in re.findall(r'\\.|.', value[1:-1], flags=re.S):
        if tok == '"':
            in_str = not in_str
        if tok == "," and not in_str:
            items.append(cur)
            cur = ""
        else:
            cur += tok
    items.append(cur)
    return [parse_string(i) for i in items if i.strip()]

def parse(text):
    m = {}
    for raw in text.split("\n"):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if "=" not in line:
            raise ValueError(f"bad line: {line}")
        key, value = (x.strip() for x in line.split("=", 1))
        if key in STRINGS:
            m[key] = parse_string(value)
        elif key in ARRAYS:
            m[key] = parse_array(value)
        # unknown keys are ignored, as the Store ignores them
    return m

def validate(m):
    errs = []
    blank = lambda s: not s.strip()
    for key, limit in (("name", 64), ("description", 280)):
        if blank(m.get(key, "")):
            errs.append(f"{key} is required")
        elif len(m[key]) > limit:
            errs.append(f"{key} too long")
    if m.get("category", "").lower() not in {c.lower() for c in CATEGORIES}:
        errs.append(f"unknown category: {m.get('category')}")
    for key in ("version", "icon"):
        if blank(m.get(key, "")):
            errs.append(f"{key} is required")
    if not m.get("download", "").startswith("https://"):
        errs.append("download must be https")
    if not re.fullmatch(r"[0-9a-fA-F]{64}", m.get("sha256", "")):
        errs.append("sha256 must be 64 hex")
    if any(map(blank, m.get("screenshots", []))):
        errs.append("empty screenshot path")
    if "video" in m and not m["video"].startswith("https://"):
        errs.append("video must be https")
    if any(map(blank, m.get("permissions", []))):
        errs.append("empty permission")
    return errs

def main():
    files = []
    for root, _, fs in os.walk("."):
        for f in fs:
            if f == "winrust.toml":
                files.append(os.path.join(root, f))
    # also explicit args
    files += sys.argv[1:]
    bad = False
    for fp in files:
        try:
            with open(fp, encoding="utf-8", newline="") as fh:
                m = parse(fh.read())
            errs = validate(m)
            if errs:
                bad = True
                print(f"{fp}:")
                for e in errs:
                    print(f"  - {e}")
            else:
                print(f"{fp}: OK")
        except Exception as e:
            bad = True
            print(f"{fp}: ERROR {e}")
    sys.exit(1 if bad else 0)

if __name__ == "__main__":
    main()