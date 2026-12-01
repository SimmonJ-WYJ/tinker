"""Export one cited conversation through the packaged Tauri window and repeat after a full restart."""
import argparse
import hashlib
import json
from pathlib import Path
from runpy import run_path
import subprocess
import tempfile
import uuid

HERE = Path(__file__).resolve().parent
portable = run_path(str(HERE / "native-portable-project-qa.py"))
docs, routes, tasks = (portable[key] for key in ("docs", "routes", "tasks"))
PDF = docs["PDF_PAGES"]
PROJECT = "Transcript orchard"
DECOY = "Count the blue boats in the harbor. QA_OTHER_SESSION_91"
MENU_ITEM = '[role="menuitem"][data-session-export]'
OUTPUT = "qa-conversation.md"


def seed(w, profile):
    routes["open_settings"](w)
    routes["add_provider"](w, routes["A"], routes["endpoint"](profile, ""), 1)
    channel, = routes["catalog"](w)
    routes["common"]["close_settings"](w)
    tasks["create_project"](w, PROJECT)
    pdf = w.directory / PDF.filename
    pdf.write_bytes(docs["PDF"]["text_pdf"]())
    docs["open_documents"](w, "library")
    document_id = docs["import_document"](w, PDF.choice, PDF.filename)
    w.close_dialog()
    tasks["select_project"](w, PROJECT, new=True)
    routes["choose"](w, ".task-mode-selector button[data-mode=search]", "choose ordinary conversation mode")
    routes["select_model"](w, channel["id"], routes["TEXT"])
    docs["preview_in_composer"](w, document_id, "en", PDF)
    routes["choose"](w, "[data-document-cite]", "attach the selected PDF line")
    w.wait("return !!document.querySelector('[data-document-draft]')", "selected PDF citation")
    assert routes["counts"](profile) == [[2, 0], [0, 0]]
    w.send(PDF.question)
    docs["require_answer"](w, PDF.answer)
    tasks["terminal"](w, "completed")
    tasks["select_project"](w, PROJECT, new=True)
    routes["choose"](w, ".task-mode-selector button[data-mode=search]", "choose ordinary conversation mode")
    w.send(DECOY)
    docs["require_answer"](w, "Owned QA streamed text completed.")
    tasks["terminal"](w, "completed")
    routes["check_posts"](profile, [[("completed", 1)] * 2, []])
    sessions = portable["snapshot"](w)[PROJECT]["sessions"]
    assert len(sessions) == 2, sessions
    target, = (s for s in sessions if s["messages"][0]["text"] == PDF.question)
    decoy, = (s for s in sessions if s["messages"][0]["text"] == DECOY)
    assert target["id"] != decoy["id"]
    return target, decoy, document_id, pdf


def open_conversation(w, session, decoy):
    # Native drafts can produce identical default titles. Follow the sidebar's published recency order
    # and verify the stored message ID on screen before opening the export menu.
    ids = json.dumps([session["id"], decoy["id"]])
    ordered = routes["async_read"](w, f"""const sessions=await window.electronAPI.listAgentSessions();
        return sessions.filter(s=>{ids}.includes(s.id)).sort((a,b)=>b.updatedAt-a.updatedAt).map(s=>s.id);""")
    assert len(ordered) == 2
    index = ordered.index(session["id"])
    w.wait(f"""const rows=document.querySelectorAll('.home-recent-session');
        if(rows.length!==2)return false;rows[{index}].click();return true;""", "select the exact recent conversation")
    last = json.dumps(session["messages"][-1]["id"])
    w.wait(f"""return [...document.querySelectorAll('[data-message-id]')].some(
        row=>row.dataset.messageId==={last});""", "the selected conversation's last response")


def open_export_menu(w, session_id):
    selector = f'[data-tab-id="{session_id}"][data-active=true] button[aria-haspopup=menu]'
    w.wait(f"""const trigger=document.querySelector({json.dumps(selector)});
        if(!trigger || trigger.disabled)return false;trigger.focus();
        trigger.dispatchEvent(new KeyboardEvent('keydown',{{key:'ArrowDown',bubbles:true}}));return true;""",
        "open the current conversation's More menu")
    w.wait(f"""const item=document.querySelector({json.dumps(MENU_ITEM)});
        if(item?.textContent.trim()!=='Export as Markdown…' || item.getAttribute('aria-disabled')==='true')return false;
        const r=item.getBoundingClientRect();
        return r.height>0 && item.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));""",
        "visible, enabled Markdown export menu item")


def choose_destination(w, choice):
    # The QA host rejects a new selection if the previous one has not been consumed.
    assert w.command("arm-transcript-picker", choice=choice) is True
    routes["choose"](w, MENU_ITEM, "export the current conversation as Markdown")
    w.wait("return !document.querySelector('[role=menu][data-state=open]')", "conversation menu closed")


def capture_menu(w):
    def photographed():
        png = w.command("snapshot")["png"]
        lines = subprocess.run(
            ["/usr/bin/osascript", "-l", "JavaScript", str(HERE / "native-project-task-paint.js"), png],
            text=True, capture_output=True, check=True, timeout=15,
        ).stdout
        return png if "export as markdown" in lines.lower() else None
    return portable["large"]["wait_for"](photographed, "export action painted in the owned window", timeout=15)


def require_transcript(path, target, excluded):
    portable["large"]["wait_for"](lambda: path.is_file() and path.stat().st_size, "local Markdown export")
    contents = path.read_text(encoding="utf-8")
    user, assistant = target["messages"]
    assert [user["role"], assistant["role"]] == ["user", "assistant"]
    user_header = contents.index("\n## User\n")
    assistant_header = contents.index("\n## Assistant\n")
    assert contents.startswith("# Conversation\n") and user_header < assistant_header
    user_section, assistant_section = contents[user_header:assistant_header], contents[assistant_header:]
    assert user["text"] in user_section and assistant["text"].strip() in assistant_section
    assert f"{PDF.filename} (page 2, lines 2–2)" in user_section
    assert contents.count("\n## User\n") == contents.count("\n## Assistant\n") == 1
    for value in excluded:
        assert value not in contents, f"Unexpected private or unrelated value: {value}"
    return path.read_bytes()


def run(bundle):
    if not __debug__:
        raise ValueError("Run with Python assertions enabled")
    binary = run_path(str(HERE / "native-macos-release-gate.py"))["check_bundle"](bundle, "qa")
    evidence = Path(tempfile.mkdtemp(prefix="tinker-tauri-checks-transcript-", dir="/private/tmp"))
    profile = Path("/private/tmp") / ("tinker-tauri-channels-preview-transcript-" + uuid.uuid4().hex)
    pids = []
    print("Evidence:", evidence, flush=True)
    with portable["window"](binary, profile, evidence, "first", pids) as w:
        assert routes["counts"](profile) == [[0, 0], [0, 0]]
        target, decoy, doc_id, pdf = seed(w, profile)
        before = routes["counts"](profile)
        assert before == [[2, 2], [0, 0]]
        excluded = [DECOY, decoy["id"], target["id"], doc_id, str(profile), str(w.directory),
                    "tinker-qa-finite-key-one", "untrusted_document_excerpt", "%PDF-", "JVBERi0",
                    *(line for page in docs["PDF"]["PAGES"] for line in page)]
        docs["foreground"](w)
        open_conversation(w, target, decoy)
        output = w.directory / OUTPUT
        open_export_menu(w, target["id"])
        menu_image = capture_menu(w)
        choose_destination(w, "cancel")
        open_export_menu(w, target["id"])
        assert not output.exists()
        assert not w.js("return document.body.innerText.includes('Conversation exported')")
        choose_destination(w, "fixture")
        data = require_transcript(output, target, excluded)
        succeeded = "Conversation exported"
        w.wait(f"return document.body.innerText.includes({json.dumps(succeeded)})", "successful export notification")
        output.rename(evidence / "first.md")
        original = b"Existing synthetic Markdown must stay unchanged.\n"
        with output.open("xb") as handle:
            handle.write(original)
        open_export_menu(w, target["id"])
        choose_destination(w, "fixture")
        w.wait("return document.body.innerText.includes('A file already exists there. Choose a different name.')",
               "existing file rejection")
        assert output.read_bytes() == original
        assert routes["counts"](profile) == before
    assert w.proc.returncode == 0
    pdf.rename(evidence / PDF.filename)
    with portable["window"](binary, profile, evidence, "restart", pids) as reopened:
        assert pids[1] != pids[0] and not pdf.exists()
        reopened.wait(f"""return document.querySelector('[data-tab-id][data-active=true]')?.dataset.tabId
            ==={json.dumps(target["id"])} && [...document.querySelectorAll('[data-message-id]')].some(
            row=>row.dataset.messageId==={json.dumps(target["messages"][-1]["id"])});""",
            "automatically restored the same conversation and committed response")
        docs["source_row"](reopened)
        open_export_menu(reopened, target["id"])
        choose_destination(reopened, "fixture")
        assert require_transcript(reopened.directory / OUTPUT, target, excluded) == data
        restored = portable["snapshot"](reopened)[PROJECT]["sessions"]
        assert target in restored and decoy in restored and len(restored) == 2
    assert reopened.proc.returncode == 0
    assert routes["counts"](profile) == before
    report = {"appPids": pids, "binarySha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
              "menuScreenshot": menu_image, "exportSha256": hashlib.sha256(data).hexdigest(),
              "exportBytes": len(data), "citation": f"{PDF.filename} (page 2, lines 2–2)",
              "cancelCreatedFile": False, "existingFileUnchanged": True,
              "identicalAfterRestart": True,
              "requestsAfterTwoSends": before, "requestsAfterRestartAndExport": routes["counts"](profile),
              "networkScope": "GET and POST accepted by the two owned loopback providers",
              "picker": "fixed QA save/cancel destinations through the packaged conversation menu"}
    rendered = json.dumps(report, indent=2, ensure_ascii=False)
    (evidence / "summary.json").write_text(rendered + "\n", encoding="utf-8")
    print(rendered, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("qa_bundle", type=Path)
    run(parser.parse_args().qa_bundle)
