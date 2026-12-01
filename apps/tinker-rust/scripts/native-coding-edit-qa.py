"""Exercise project-scoped Coding file edits in an isolated packaged macOS QA window."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
from runpy import run_path
import shutil
import tempfile
import uuid

HERE = Path(__file__).resolve().parent
docs = run_path(str(HERE / "native-project-document-qa.py"))
portable = run_path(str(HERE / "native-portable-project-qa.py"))
large = run_path(str(HERE / "native-large-image-qa.py"))
routes, tasks, foreground = docs["routes"], docs["tasks"], docs["foreground"]

ALPHA, BETA = "Project Alpha", "Project Beta"
ALPHA_NOTE_INIT = "alpha line one\nalpha line two\nalpha line three\n"
ALPHA_NOTE_EDITED = "alpha line one\nalpha line two (edited)\nalpha line three\n"
BETA_NOTE_INIT = "beta line one\nbeta line two\nbeta line three\n"
BETA_NOTE_EXTERNAL = "external note\n" + BETA_NOTE_INIT
BETA_NOTE_FINAL = "external note\nbeta line one\nbeta line two (edited)\nbeta line three\n"

PROMPT_EDIT = "[qa:coding-edit] Update notes.txt in Project Alpha"
PROMPT_STALE = "[qa:coding-stale] Update notes.txt in Project Beta"
PROMPT_DENY = "[qa:coding-deny] Propose an edit to deny"
PROMPT_CANCEL = "[qa:coding-cancel] Propose an edit to cancel"
PROMPT_SWITCH = "[qa:coding-switch] Switch away and quit while pending"


def sha256_path(path):
    return sha256(path.read_bytes()).hexdigest()


def bind_project(w, name, choice):
    tasks["create_project"](w, name)
    w.wait(
        """const el=document.querySelector('[data-testid=project-directory]');
           return el?.dataset.directoryStatus==='unbound';""",
        f"{name} directory unbound",
    )
    assert w.command("arm-project-folder", choice=choice) is True
    routes["choose"](w, "[data-testid=project-directory] button", f"bind {name} directory")
    w.wait(
        """const el=document.querySelector('[data-testid=project-directory]');
           return el?.dataset.directoryStatus==='bound' && !!el.querySelector('button:not(:disabled)');""",
        f"{name} directory bound",
    )


def open_coding_project(w, project_name):
    routes["named"](w, "aside button, nav button, button", ["New session", "新建会话"])
    w.wait(
        """const editor=document.querySelector('.ProseMirror[contenteditable=true]');
           const coding=document.querySelector('.task-mode-selector button[data-mode=coding]');
           return !!editor && !!coding && !coding.disabled;""",
        "home composer ready",
    )
    routes["choose"](w, ".task-mode-selector button[data-mode=coding]", "switch to Coding mode")
    w.wait(
        """const row=document.querySelector('.coding-project-row[data-open=true]');
           return !!row?.querySelector('.coding-project-picker');""",
        "coding project picker visible",
    )
    already = w.js(
        f"""const p=document.querySelector('.coding-project-picker');
            return !!p && p.innerText.includes({json.dumps(project_name)});"""
    )
    if not already:
        w.wait(
            f"""const items=[...document.querySelectorAll('[data-radix-popper-content-wrapper] button, [role=dialog] button')];
                const match=items.find(b=>b.innerText.includes({json.dumps(project_name)}));
                if(match && !match.disabled){{match.click();return true;}}
                const trigger=document.querySelector('.coding-project-picker');
                if(trigger && !trigger.disabled && trigger.getAttribute('aria-expanded')!=='true'){{trigger.click();}}
                return false;""",
            f"select {project_name} from coding picker",
        )
    w.wait(
        f"""const p=document.querySelector('.coding-project-picker');
            const coding=document.querySelector('.task-mode-selector button[data-mode=coding]');
            return !!p && p.innerText.includes({json.dumps(project_name)})
                && coding?.getAttribute('aria-pressed')==='true';""",
        f"{project_name} active in Coding mode",
    )
    w.ready()


def wait_diff_banner(w, project_name, revision="1", stale=False):
    return w.wait(
        f"""const diff=document.querySelector('[data-permission-diff=true]');
            if(!diff)return false;
            const proj=diff.querySelector('[data-permission-project]')?.dataset.permissionProject;
            const file=diff.querySelector('[data-permission-file]')?.dataset.permissionFile;
            const rev=diff.dataset.approvalRevision;
            const hash=diff.dataset.approvalHash;
            const staleEl=diff.querySelector('[data-permission-stale=true]');
            if(proj!=={json.dumps(project_name)} || file!=='notes.txt' || rev!=={json.dumps(revision)} || !hash)return false;
            if(Boolean(staleEl)!=={json.dumps(stale)})return false;
            return {{hash, rev, text: diff.innerText}};""",
        f"diff banner for {project_name} rev {revision}",
    )


def click_permission_option(w, labels):
    w.wait(
        f"""const opts=[...document.querySelectorAll('[role=option]')];
            const hit=opts.find(o=>{json.dumps(labels)}.some(l=>o.innerText.includes(l)));
            if(!hit)return false;hit.click();return true;""",
        "click permission option " + labels[0],
    )


def open_project_session(w, project_name, fragment):
    tasks["select_project"](w, project_name)
    count = w.wait(
        "return document.querySelectorAll('.project-overview__sessions button').length || false",
        f"session list for {project_name}",
    )
    for idx in range(count):
        if idx > 0:
            tasks["select_project"](w, project_name)
        w.wait(
            f"""const rows=document.querySelectorAll('.project-overview__sessions button');
                const row=rows[{idx}];if(!row)return false;row.click();return true;""",
            f"open {project_name} session #{idx}",
        )
        w.ready()
        if w.js(f"return document.body.innerText.includes({json.dumps(fragment)})"):
            return
    raise AssertionError(f"Could not find {project_name} session containing {fragment!r}")


def run(bundle):
    if not __debug__:
        raise ValueError("Python assertions are required")
    binary = run_path(str(HERE / "native-macos-release-gate.py"))["check_bundle"](bundle, "qa")
    evidence = Path(tempfile.mkdtemp(prefix="tinker-tauri-checks-coding-", dir="/private/tmp"))
    root = Path("/private/tmp") / ("tinker-tauri-channels-preview-coding-" + uuid.uuid4().hex)
    pids = []
    shots = {}
    print("Evidence:", evidence, flush=True)

    with portable["window"](binary, root, evidence, "coding-main", pids) as w:
        first_pid = w.proc.pid
        dir_a = w.directory / "qa-project-folder-a"
        dir_b = w.directory / "qa-project-folder-b"
        dir_a.mkdir(mode=0o700)
        dir_b.mkdir(mode=0o700)
        note_a = dir_a / "notes.txt"
        note_b = dir_b / "notes.txt"
        note_a.write_text(ALPHA_NOTE_INIT, encoding="utf-8")
        note_b.write_text(BETA_NOTE_INIT, encoding="utf-8")
        beta_sha_0 = sha256_path(note_b)

        routes["open_settings"](w)
        routes["add_provider"](w, routes["A"], routes["endpoint"](root, ""), 1)
        channel, = routes["catalog"](w)
        routes["common"]["close_settings"](w)
        routes["select_model"](w, channel["id"], routes["TEXT"])

        bind_project(w, ALPHA, "fixture-a")
        bind_project(w, BETA, "fixture-b")

        # 场景 1：Alpha 预览完整 diff 后确认，仅修改 Alpha notes.txt 一次。
        open_coding_project(w, ALPHA)
        w.send(PROMPT_EDIT)
        banner1 = wait_diff_banner(w, ALPHA, revision="1", stale=False)
        assert "-alpha line two" in banner1["text"] and "+alpha line two (edited)" in banner1["text"], banner1
        foreground(w)
        shot_diff = evidence / "diff-preview.png"
        shutil.copy2(w.command("snapshot")["png"], shot_diff)
        shots["diff-preview"] = str(shot_diff)

        click_permission_option(w, ["Allow", "允许"])
        w.wait(
            "return !document.querySelector('.agent-composer__stop') && !document.querySelector('[data-permission-diff=true]') && document.body.innerText.includes('Updated Project Alpha notes.txt cleanly.')",
            "alpha coding edit completed",
        )
        assert note_a.read_text(encoding="utf-8") == ALPHA_NOTE_EDITED
        assert sha256_path(note_b) == beta_sha_0
        alpha_sha_final = sha256_path(note_a)

        # 场景 2：Beta 确认前文件被外部修改，触发 stale 警告和 r2 重确认，合并保留外部修改。
        open_coding_project(w, BETA)
        w.send(PROMPT_STALE)
        banner_b1 = wait_diff_banner(w, BETA, revision="1", stale=False)
        note_b.write_text(BETA_NOTE_EXTERNAL, encoding="utf-8")
        click_permission_option(w, ["Allow", "允许"])
        banner_b2 = wait_diff_banner(w, BETA, revision="2", stale=True)
        assert banner_b2["hash"] != banner_b1["hash"], (banner_b1, banner_b2)
        assert note_b.read_text(encoding="utf-8") == BETA_NOTE_EXTERNAL
        assert "external note" in banner_b2["text"]
        foreground(w)
        shot_stale = evidence / "stale-reconfirm.png"
        shutil.copy2(w.command("snapshot")["png"], shot_stale)
        shots["stale-reconfirm"] = str(shot_stale)

        click_permission_option(w, ["Allow", "允许"])
        w.wait(
            "return !document.querySelector('.agent-composer__stop') && !document.querySelector('[data-permission-diff=true]') && document.body.innerText.includes('Updated Project Beta notes.txt cleanly.')",
            "beta coding stale edit completed after r2",
        )
        assert note_b.read_text(encoding="utf-8") == BETA_NOTE_FINAL
        assert sha256_path(note_a) == alpha_sha_final
        beta_sha_final = sha256_path(note_b)

        # 场景 3：拒绝修改，两份文件均不写入。
        open_coding_project(w, BETA)
        w.send(PROMPT_DENY)
        wait_diff_banner(w, BETA, revision="1", stale=False)
        click_permission_option(w, ["Deny", "拒绝"])
        w.wait(
            "return !document.querySelector('.agent-composer__stop') && !document.querySelector('[data-permission-diff=true]') && document.body.innerText.includes('Skipped denied edit.')",
            "denied edit did not execute",
        )
        assert sha256_path(note_a) == alpha_sha_final and sha256_path(note_b) == beta_sha_final

        # 场景 4：待确认期间点击 Stop 取消，两份文件均不写入。
        open_coding_project(w, BETA)
        w.send(PROMPT_CANCEL)
        wait_diff_banner(w, BETA, revision="1", stale=False)
        routes["choose"](w, ".agent-composer__stop", "cancel pending coding turn")
        w.wait(
            "return !document.querySelector('.agent-composer__stop') && !document.querySelector('[data-permission-diff=true]')",
            "cancelled coding turn settled",
        )
        assert sha256_path(note_a) == alpha_sha_final and sha256_path(note_b) == beta_sha_final

        # 场景 5a：待确认期间切换项目并直接退出，不得误写。
        open_coding_project(w, ALPHA)
        w.send(PROMPT_SWITCH)
        wait_diff_banner(w, ALPHA, revision="1", stale=False)
        tasks["select_project"](w, BETA)
        w.wait("return !document.querySelector('[data-permission-diff=true]')", "beta overview shows no alpha banner")
        assert sha256_path(note_a) == alpha_sha_final and sha256_path(note_b) == beta_sha_final
        posts_before_restart = routes["counts"](root)[0][1]

    # 场景 5b：重启新进程，不得重放未确认修改，只读查看历史结果且新增 HTTP 为 0。
    with portable["window"](binary, root, evidence, "coding-restart", pids) as w2:
        assert w2.proc.pid != first_pid
        assert sha256_path(note_a) == alpha_sha_final and sha256_path(note_b) == beta_sha_final
        open_project_session(w2, ALPHA, "Update notes.txt in Project Alpha")
        w2.wait(
            "return document.body.innerText.includes('Updated Project Alpha notes.txt cleanly.') && !document.querySelector('[data-permission-diff=true]')",
            "reopened alpha completed coding result read-only",
        )
        foreground(w2)
        shot_reopen = evidence / "reopened-history.png"
        shutil.copy2(w2.command("snapshot")["png"], shot_reopen)
        shots["reopened-history"] = str(shot_reopen)

        open_project_session(w2, ALPHA, "Switch away and quit while pending")
        w2.wait("return !document.querySelector('[data-permission-diff=true]')", "pending quit session does not replay permission")
        open_project_session(w2, BETA, "Update notes.txt in Project Beta")
        w2.wait(
            "return document.body.innerText.includes('Updated Project Beta notes.txt cleanly.') && !document.querySelector('[data-permission-diff=true]')",
            "reopened beta completed coding result",
        )
        assert routes["counts"](root)[0][1] == posts_before_restart
        assert routes["counts"](root)[1][1] == 0
        assert sha256_path(note_a) == alpha_sha_final and sha256_path(note_b) == beta_sha_final

    report = {
        "evidence": str(evidence),
        "pids": pids,
        "postsBeforeRestart": posts_before_restart,
        "postsAfterRestart": routes["counts"](root)[0][1],
        "screenshots": shots,
    }
    (evidence / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report, indent=2), flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("bundle")
    run(Path(parser.parse_args().bundle))


if __name__ == "__main__":
    main()
