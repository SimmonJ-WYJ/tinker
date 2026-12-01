"""Verify partial conversation search through a packaged Channels QA window."""
import argparse
import hashlib
import json
from pathlib import Path
from runpy import run_path
import tempfile
import time
import uuid

HERE = Path(__file__).resolve().parent
portable = run_path(str(HERE / "native-portable-project-qa.py"))
projects = run_path(str(HERE / "native-project-qa.py"))
routes, docs = portable["routes"], portable["docs"]
common = routes["common"]
FIELD = '[role=dialog][data-state=open] input'
QUERY = projects["QUERY"]
SENTENCE = "The alpine larch colour is amber."
PARTIAL = "Couldn't search messages in 1 conversation."
ZH_PARTIAL = "有 1 个对话的消息未能搜索。"
NO_HITS = "No matches in the messages searched."


def open_search(w):
    routes["named"](w, "button", ["Search", "搜索"])
    w.wait(f"return !!document.querySelector('{FIELD}')", "打开全局会话搜索")


def query(w, text):
    routes["input_value"](w, FIELD, text)


def matching_row(w, expected_status=None):
    return w.wait(f"""const d=document.querySelector('[role=dialog][data-state=open]');
        const rows=[...(d?.querySelectorAll('[data-index]')??[])];
        const status=d?.querySelector('[role=status]')?.innerText.trim()??null;
        if(rows.length!==1 || status!=={json.dumps(expected_status)})return false;
        const row=rows[0];
        return row.innerText.includes({json.dumps(projects['A'])}) &&
            row.innerText.includes({json.dumps(SENTENCE)}) &&
            row.querySelector('mark')?.textContent.toLowerCase()==={json.dumps(QUERY)} && row.innerText;""",
        "找到健康会话的准确匹配及预期提示")


def capture_status(w, label):
    # 隐藏窗口的快照可能只是上一帧；只记录前台、已绘制并命中警告文本的窗口。
    w.command("activate-owned-window")
    w.command("focus")
    deadline = time.monotonic() + 4
    while True:
        native = w.command("foreground-state")
        view = w.js("""const d=document.querySelector('[role=dialog][data-state=open]');
            const status=d.querySelector('[role=status]'), rect=status.getBoundingClientRect();
            return {visibility:document.visibilityState, status:status.innerText.trim(),
                dialogState:d.dataset.state, bounds:d.getBoundingClientRect().toJSON(),
                animations:d.getAnimations().map(a=>a.playState),
                opacity:getComputedStyle(d).opacity, query:d.querySelector('input').value,
                results:[...d.querySelectorAll('[data-index]')].map(el=>el.innerText),
                hitTest:status.contains(document.elementFromPoint(rect.x+rect.width/2,rect.y+rect.height/2))};""")
        if (docs["is_foreground"](native) and view["visibility"] == "visible" and
                view["opacity"] == "1" and view["hitTest"]):
            return {"native": native, "webview": view, "screenshot": w.command("snapshot")["png"]}
        if time.monotonic() >= deadline:
            snapshot = w.js("""const d=document.querySelector('[role=dialog][data-state=open]');
                return {outerHTML:d.outerHTML, styles:[d,...d.querySelectorAll('input,[role=status],[data-index],mark')].map(el=>{
                    const css=getComputedStyle(el);
                    return {tag:el.tagName,role:el.getAttribute('role'),bounds:el.getBoundingClientRect().toJSON(),
                        font:css.font,lineHeight:css.lineHeight,color:css.color,background:css.backgroundColor,
                        position:css.position,display:css.display,visibility:css.visibility,opacity:css.opacity};
                })};""")
            path = w.directory / f"search-dialog-{label}.json"
            path.write_text(json.dumps(snapshot, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
            return {"native": native, "webview": view, "screenshot": None, "domEvidence": str(path)}
        time.sleep(.25)


def follow(w, expected_id):
    routes["choose"](w, '[role=dialog][data-state=open] [data-index="0"]', "打开匹配的历史消息")
    w.wait(f"""const row=document.activeElement?.closest('[data-message-id]');
        return row?.dataset.messageId==={json.dumps(expected_id)} && row.dataset.messageRole==='user'
            && row.innerText.includes({json.dumps(SENTENCE)}) &&
            !document.querySelector('[role=dialog][data-state=open]');""", "焦点到达原消息")


def damage_for_restart(profile):
    seeds = (profile / "desktop-runtime-v1").glob("electron-import-*/imported-session-v1.json")
    affected, = [path for path in seeds if json.loads(path.read_bytes())["session"]["title"] == projects["B"]]
    seed = json.loads(affected.read_bytes())
    seed["messages"][0]["text"] = "Synthetic offline damage after a clean exit."
    common["json_file"](affected, seed)
    return affected


def identity(path):
    return {"sha256": hashlib.sha256(path.read_bytes()).hexdigest(), "mtimeNs": path.stat().st_mtime_ns}


def accept(bundle):
    if not __debug__:
        raise ValueError("Run with Python assertions enabled")
    binary = run_path(str(HERE / "native-macos-release-gate.py"))["check_bundle"](bundle, "qa")
    evidence = Path(tempfile.mkdtemp(prefix="tinker-tauri-checks-partial-history-", dir="/private/tmp"))
    profile = Path("/private/tmp") / ("tinker-tauri-channels-preview-partial-history-" + uuid.uuid4().hex)
    print("验收证据", evidence, flush=True)
    pids = []
    with portable["window"](binary, profile, evidence, "healthy", pids) as w:
        assert routes["counts"](profile) == [[0, 0], [0, 0]]
        routes["open_settings"](w)
        routes["add_provider"](w, routes["A"], routes["endpoint"](profile, ""), 1)
        channel, = routes["catalog"](w)
        common["close_settings"](w)
        routes["select_model"](w, channel["id"], routes["TEXT"])
        w.send("Confirm this isolated conversation search acceptance run.")
        docs["require_answer"](w, "Owned QA streamed text completed.")
        baseline = routes["counts"](profile)
        assert baseline == [[2, 1], [0, 0]], baseline
        fixture = w.directory / "qa-electron-copy"
        source_ids = projects["seed"](fixture)
        source_hashes = common["source_digests"](fixture)
        common["import_button"](w)
        common["select_folder"](w, "fixture")
        common["count_report"](w, 3, 0, 0)
        common["close_settings"](w)
        metadata = projects["state"](w)["sessions"]
        sid, = [session_id for session_id, _, title in metadata if title == projects["A"]]
        expected_id = f"electron-import:{sid}:{source_ids[SENTENCE]}"
        open_search(w)
        query(w, QUERY)
        healthy_row = matching_row(w)
        follow(w, expected_id)
        # 退出前转到另一会话，确保下次点击命中需要真正切回原会话。
        assert projects["G"] in common["search"](w, "independent observations")
        w.wait("return document.activeElement?.closest('[data-message-id]')?.innerText.includes('Independent observations stay global.')",
               "在另一条会话退出")
        assert routes["counts"](profile) == baseline

    # 仅改本轮临时目录中的合成导入副本，故意保留原来的完整性标记。
    damaged = damage_for_restart(profile)
    initial_damage = identity(damaged)
    with portable["window"](binary, profile, evidence, "damaged", pids) as w:
        assert pids[0] != pids[1]
        w.command("activate-owned-window")
        open_search(w)
        query(w, QUERY)
        assert matching_row(w, PARTIAL) == healthy_row
        english_window = capture_status(w, "en")
        follow(w, expected_id)
        open_search(w)
        query(w, "absent-qa-00987")
        w.wait(f"""const d=document.querySelector('[role=dialog][data-state=open]');
            return d?.querySelector('[role=status]')?.innerText.trim()==={json.dumps(PARTIAL)} &&
                d.innerText.includes({json.dumps(NO_HITS)}) && !d.querySelector('[data-index]');""",
            "无匹配时仍说明搜索不完整")
        routes["choose"](w, '[role=dialog] input + button', "清空关键字")
        w.wait(f"""const i=document.querySelector('{FIELD}');const d=i?.closest('[role=dialog]');
            return i?.value==='' && d?.innerText.includes('Type a keyword') &&
                !d.querySelector('[role=status], [data-index]');""", "清空后移除匹配和警告")
        query(w, QUERY)
        matching_row(w, PARTIAL)
        follow(w, expected_id)
        docs["switch_language"](w, "zh")
        open_search(w)
        query(w, QUERY)
        assert matching_row(w, ZH_PARTIAL) == healthy_row
        chinese_window = capture_status(w, "zh")
        follow(w, expected_id)
        assert routes["counts"](profile) == baseline

    assert identity(damaged) == initial_damage
    assert common["source_digests"](fixture) == source_hashes
    assert routes["counts"](profile) == baseline
    summary = {
        "pids": pids, "binarySha256": identity(binary)["sha256"],
        "matchedRow": healthy_row, "focusedMessageId": expected_id, "englishPartialStatus": PARTIAL,
        "chinesePartialStatus": ZH_PARTIAL, "englishWindow": english_window, "chineseWindow": chinese_window,
        "partialNoHits": NO_HITS, "cleared": True,
        "damagedSeedUnchanged": initial_damage, "unchangedInputFiles": len(source_hashes),
        "afterExplicitControl": baseline, "afterSearchAndRestart": routes["counts"](profile),
        "networkScope": "GET/POST at both isolated local mock providers",
    }
    rendered = json.dumps(summary, indent=2, ensure_ascii=False)
    (evidence / "summary.json").write_text(rendered + "\n", encoding="utf-8")
    print(rendered, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("qa_bundle", type=Path)
    accept(parser.parse_args().qa_bundle)
