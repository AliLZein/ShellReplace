"""Self-check of check-store-manifest.py against the Store's rules (#2197): python scripts/test_check_store_manifest.py"""
import pathlib, runpy, subprocess, sys, tempfile

c = runpy.run_path(str(pathlib.Path(__file__).with_name("check-store-manifest.py")))
BASE = {"name": '"Fixture"', "description": '"Synthetic"', "category": '"Tools"', "version": '"1.0.0"',
        "download": '"https://example.invalid/f.zip"', "sha256": '"' + "a" * 64 + '"', "icon": '"icon.png"'}

def ok(**change):
    text = "\n".join(f"{k} = {v}" for k, v in {**BASE, **change}.items())
    try:
        return not c["validate"](c["parse"](text))
    except ValueError:
        return False

assert ok()
assert ok(category='"tools"') and ok(custom_metadata="42")
assert ok(permissions='["a, b", "c",]') and ok(name='"' + '\\"' * 64 + '"')
for bad in ({"name": '"   "'}, {"video": '""'}, {"screenshots": '"store/preview.png"'},
            {"permissions": '["   "]'}, {"icon": '["x"]'}, {"name": '"' + "a" * 65 + '"'}):
    assert not ok(**bad), bad

# Exercise the file-reading CLI as well as the pure parser. Python's universal
# newline handling must not turn a bare CR into a field separator.
script = pathlib.Path(__file__).with_name("check-store-manifest.py").resolve()
manifest = "\n".join(f"{k} = {v}" for k, v in BASE.items())
cases = [
    ("LF", manifest, 0),
    ("CRLF", manifest.replace("\n", "\r\n"), 0),
    ("bare CR", manifest.replace("\n", "\r"), 1),
    ("mixed separators", manifest.replace("\n", "\r", 1), 1),
    ("CR inside value", manifest.replace("Synthetic", "Syn\rthetic"), 0),
]
with tempfile.TemporaryDirectory() as directory:
    fixture = pathlib.Path(directory) / "fixture.toml"
    for label, contents, expected in cases:
        fixture.write_bytes(contents.encode("utf-8"))
        run = subprocess.run([sys.executable, "-X", "utf8", str(script), str(fixture)],
                             cwd=directory, capture_output=True, text=True)
        assert run.returncode == expected, (label, run.returncode, run.stdout, run.stderr)

print("OK")
