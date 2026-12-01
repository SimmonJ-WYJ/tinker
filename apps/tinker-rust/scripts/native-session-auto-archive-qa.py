"""Exercise opt-in auto-archive and manual restore in an isolated macOS Channels QA bundle."""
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
routes, tasks, docs = (portable[key] for key in ("routes", "tasks", "docs"))
common = routes["common"]
OLD, PINNED, RECENT = (projects[key] for key in ("A", "B", "G"))
NORTH = "Northern archive fixture"
SOUTH = "Coastal archive fixture"
DAY = 86_400_000
RECENT_ROWS = ".home-recent-session span.truncate"
ARCHIVED_ROWS = '[role="dialog"] [role="button"] span.truncate'
ARCHIVE_CONTROL = """const label=[...document.querySelectorAll('[role=dialog] div')]
    .find(el=>el.children.length===0 && el.textContent==='Auto archive');
    const trigger=label?.parentElement?.parentElement?.querySelector('[role=combobox]');"""


def seed(root):
    projects["seed"](root)
    idx = root / "agent-workspaces.json"
    catalog = json.loads(idx.read_text())
    for project in catalog["workspaces"]:
        project["name"] = {"orchard-north": NORTH, "orchard-coast": SOUTH}[project["slug"]]
    common["json_file"](idx, catalog)
    now = time.time_ns() // 1_000_000
    idx = root / "agent-sessions.json"
    sessions = json.loads(idx.read_text())
    for session in sessions["sessions"]:
        session["updatedAt"] = now - {OLD: 20, PINNED: 21, RECENT: 1}[session["title"]] * DAY
        session["pinned"] = session["title"] == PINNED
    common["json_file"](idx, sessions)
    return {row["title"]: row["updatedAt"] for row in sessions["sessions"]}


def titles(w, selector, expected):
    names = json.dumps(sorted(expected))
    return w.wait(f"""const titles=[...document.querySelectorAll({json.dumps(selector)})]
        .map(el=>el.textContent.trim()).filter(t=>{json.dumps([OLD, PINNED, RECENT])}.includes(t)).sort();
        return JSON.stringify(titles)===JSON.stringify({names}) && {{titles}};""", "visible titles " + names)


def change_policy(w, previous, target):
    w.wait(ARCHIVE_CONTROL + f"""
        if(trigger?.textContent.trim()!=={json.dumps(previous)} || trigger.disabled)return false;
        trigger.focus();trigger.dispatchEvent(new KeyboardEvent('keydown',{{key:'ArrowDown',bubbles:true}}));return true;""",
           "open General auto-archive control at " + previous)
    w.wait(f"""const opt=[...document.querySelectorAll('[role=option]')].find(el=>el.textContent.trim()==={json.dumps(target)});
        if(!opt)return false;opt.focus();opt.dispatchEvent(new KeyboardEvent('keydown',{{key:'Enter',bubbles:true}}));return true;""",
           "select " + target)
    w.wait(ARCHIVE_CONTROL + f"return !document.querySelector('[role=listbox]') && trigger?.textContent.trim()==={json.dumps(target)};",
           "General shows " + target)


def archived(w):
    routes["named"](w, "[role=dialog] button", ["Archived"])


def records(w):
    return routes["async_read"](w, f"""const api=window.electronAPI,sessions=await api.listAgentSessions();
        return Object.fromEntries(await Promise.all(sessions.filter(s=>{json.dumps([OLD, PINNED, RECENT])}.includes(s.title))
          .map(async s=>[s.title,{{id:s.id,workspace:s.workspaceId??null,pinned:!!s.pinned,archived:!!s.archived,
          updatedAt:s.updatedAt,messages:(await api.getAgentSessionSDKMessages(s.id))
            .filter(m=>['user','assistant'].includes(m.type)).map(m=>[m.type,m.uuid,m.message.content])}}])));""")


def accept(bundle):
    if not __debug__:
        raise ValueError("Run with Python assertions enabled")
    binary = run_path(str(HERE / "native-macos-release-gate.py"))["check_bundle"](bundle, "qa")
    evidence = Path(tempfile.mkdtemp(prefix="tinker-tauri-checks-auto-archive-", dir="/private/tmp"))
    profile = Path("/private/tmp") / ("tinker-tauri-channels-preview-auto-archive-" + uuid.uuid4().hex)
    print("Evidence:", evidence, flush=True)
    pids = []
    with portable["window"](binary, profile, evidence, "enable", pids) as w:
        assert routes["counts"](profile) == [[0, 0], [0, 0]]
        routes["open_settings"](w)
        routes["add_provider"](w, routes["A"], routes["endpoint"](profile, ""), 1)
        channel, = routes["catalog"](w)
        common["close_settings"](w)
        routes["select_model"](w, channel["id"], routes["TEXT"])
        w.send("Report that the synthetic archive control is ready.")
        docs["require_answer"](w, "Owned QA streamed text completed.")
        routes["check_posts"](profile, [[("completed", 1)], []])
        positive = routes["counts"](profile)
        fixture = w.directory / "qa-electron-copy"
        timestamps = seed(fixture)
        digests = common["source_digests"](fixture)
        common["import_button"](w)
        common["select_folder"](w, "fixture")
        common["count_report"](w, 3, 0, 0)
        common["close_settings"](w)
        titles(w, RECENT_ROWS, [OLD, PINNED, RECENT])
        before = records(w)
        assert {title: row["updatedAt"] for title, row in before.items()} == timestamps
        assert before[PINNED]["pinned"] and all(not value["archived"] for value in before.values())
        assert before[OLD]["workspace"] and before[PINNED]["workspace"] and before[OLD]["workspace"] != before[PINNED]["workspace"]
        tasks["select_project"](w, NORTH)
        common["import_button"](w)
        change_policy(w, "Disabled", "7 days")
        # 先看已挂载页面，避免由脚本读取列表触发清扫，掩盖真实页面未更新。
        archived(w)
        titles(w, ARCHIVED_ROWS, [OLD])
        figure = routes["images"]["painted"](w, [OLD])["png"]
        common["close_settings"](w)
        titles(w, RECENT_ROWS, [PINNED, RECENT])
        expected = {**before, OLD: {**before[OLD], "archived": True, "updatedAt": before[OLD]["updatedAt"] + 1}}
        assert records(w) == expected
        tasks["select_project"](w, SOUTH)
        common["import_button"](w)
        archived(w)
        w.wait("return document.querySelector('[role=dialog]')?.innerText.includes('No archived conversations in this project');",
               "other project's Archived view excludes the northern conversation")
        titles(w, ARCHIVED_ROWS, [])
        common["close_settings"](w)
        assert routes["counts"](profile) == positive
    with portable["window"](binary, profile, evidence, "reopen", pids) as w:
        titles(w, RECENT_ROWS, [PINNED, RECENT])
        assert records(w) == expected
        tasks["select_project"](w, NORTH)
        common["import_button"](w)
        w.wait(ARCHIVE_CONTROL + "return trigger?.textContent.trim()==='7 days';", "persisted archive policy")
        archived(w)
        titles(w, ARCHIVED_ROWS, [OLD])
        w.wait(f"""const span=[...document.querySelectorAll({json.dumps(ARCHIVED_ROWS)})].find(el=>el.textContent.trim()==={json.dumps(OLD)});
            const row=span?.closest('[role=button]');if(!row)return false;row.focus();
            const b=row.querySelector('button[aria-label=Unarchive]');if(!b||b.disabled||getComputedStyle(b.parentElement).pointerEvents==='none')return false;
            b.click();return true;""", "focused archived row's Unarchive button")
        titles(w, ARCHIVED_ROWS, [])
        common["close_settings"](w)
        titles(w, RECENT_ROWS, [OLD, PINNED, RECENT])
        w.wait(f"""const span=[...document.querySelectorAll({json.dumps(RECENT_ROWS)})]
            .find(el=>el.textContent.trim()==={json.dumps(OLD)});if(!span)return false;span.closest('[role=button]').click();return true;""",
               "open restored conversation from Recent")
        w.wait("return [...document.querySelectorAll('[data-message-role=assistant]')].some(row=>row.innerText.includes('Recorded the amber observation.'));",
               "restored imported assistant message")
        restored_image = routes["images"]["painted"](w, ["Recorded the amber observation"])["png"]
        restored = records(w)
        assert restored[OLD] == {**before[OLD], "updatedAt": restored[OLD]["updatedAt"]}
        assert restored[OLD]["updatedAt"] >= before[OLD]["updatedAt"]
        assert restored[PINNED] == before[PINNED] and restored[RECENT] == before[RECENT]
        assert routes["counts"](profile) == positive
    assert len(set(pids)) == 2 and common["source_digests"](fixture) == digests
    report = {"pids": pids, "binarySha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
              "archiveScreenshot": figure, "restoredScreenshot": restored_image, "archived": OLD, "protected": [PINNED, RECENT],
              "restoredAssistantMessage": "Recorded the amber observation.", "policyDaysAfterRestart": 7,
              "requestsAfterExplicitControl": positive, "requestsAfterRestore": routes["counts"](profile),
              "networkScope": "GET and POST at the two owned loopback providers",
              "archiveTimestampDeltaMs": expected[OLD]["updatedAt"] - before[OLD]["updatedAt"],
              "sourceFilesUnchanged": len(digests)}
    rendered = json.dumps(report, indent=2)
    (evidence / "summary.json").write_text(rendered + "\n")
    print(rendered, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("qa_bundle", type=Path)
    accept(parser.parse_args().qa_bundle)
