"""Bundle the web host and Rust engine into one offline file."""
from base64 import b64encode
from pathlib import Path
from subprocess import run

root = Path(__file__).resolve().parents[1]
target = root / "target"
triple = "wasm32-unknown-unknown"
run(["cargo", "build", "--locked", "--release", "--target", triple,
     "--target-dir", target, "-p", "oxyloops-web"], check=True, cwd=root)
run(["wasm-bindgen", "--target", "no-modules", "--out-dir", target / "ui",
     target / triple / "release/oxyloops_web.wasm"], check=True, cwd=root)
web = root / "web"
html = (web / "index.html").read_text(encoding="utf-8")
for key, path in [("STYLE", web / "style.css"), ("ENGINE", target / "ui/oxyloops_web.js"),
                  ("WORKER", web / "render.js"), ("APP", web / "app.js")]:
    html = html.replace(f"/*{key}*/", path.read_text(encoding="utf-8"))
wasm = (target / "ui/oxyloops_web_bg.wasm").read_bytes()
dest = root / "dist/OxyLoops.html"
dest.parent.mkdir(exist_ok=True)
dest.write_text(html.replace("WASM_BASE64", b64encode(wasm).decode()), encoding="utf-8")
print(dest)
