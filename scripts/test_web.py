"""Offline browser smoke test. Run after scripts/build.py."""
import json
import shutil
import wave
from pathlib import Path
from playwright.sync_api import sync_playwright

root = Path(__file__).resolve().parents[1]
with sync_playwright() as pw:
    browser = pw.chromium.launch(executable_path=shutil.which("chromium"))
    page = browser.new_page(viewport={"width": 1280, "height": 850})
    page.set_default_timeout(4500)
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.route("https://oxyloops.test/", lambda r: r.fulfill(path=root / "dist/OxyLoops.html"))
    page.goto("https://oxyloops.test/")
    assert page.locator(".pad").count() == 96
    assert page.is_disabled("#export")
    page.click(".pad")
    page.click("#play")
    page.wait_for_function("source && audio.currentTime > 0.15 && position() > 0.04")
    page.fill("#bpm", "150")
    page.press("#bpm", "Enter")
    page.wait_for_function("source.buffer.length === 76800")
    page.click("#stop")
    page.click(".switch")
    assert page.is_disabled("#export")
    page.click("#undo")
    assert page.is_enabled("#export")
    page.click("#redo")
    assert page.is_disabled("#export")
    page.click("#undo")
    page.click(".velocity")
    page.screenshot(path=root / "target/editor.png")
    with page.expect_download() as download:
        page.click("#save")
    project = download.value.path()
    saved = json.loads(project.read_text())
    assert 40 <= saved["tracks"][0]["steps"][0] <= 60
    page.click("#clear")
    assert page.is_disabled("#export")
    page.set_input_files("#file", project)
    page.wait_for_selector("#export:enabled")
    page.set_input_files("#file", {"name":"invalid.json","mimeType":"application/json","buffer":b"{}"})
    page.get_by_text("Cannot open", exact=False).wait_for()
    assert page.evaluate("song") == saved
    with page.expect_download() as download:
        page.click("#export")
    with wave.open(str(download.value.path())) as wav:
        assert wav.getparams()[:4] == (1, 2, 48000, 76800)
        assert any(wav.readframes(76800))
    assert not errors, errors
    browser.close()
    print("Browser checks passed")
