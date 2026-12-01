"""Exercise project-scoped native document search and explicit citation in two real QA app processes."""
import argparse
import hashlib
import json
from pathlib import Path
import plistlib
from runpy import run_path
import tempfile
import uuid

HERE = Path(__file__).resolve().parent
portable = run_path(str(HERE / "native-portable-project-qa.py"))
docs, routes, tasks = portable["docs"], portable["routes"], portable["tasks"]
MARKDOWN, PDF = docs["MARKDOWN"], docs["PDF_PAGES"]
TXT = "qa-project-other.txt"
QUERY = "cedar_42"
TEXT_LINE = "QA_OTHER_PROJECT_65 CEDAR_42 雪松笔记"
OTHER_LINE = "QA_OTHER_PROJECT_65 CEDAR_42 other project"
WRAPPED_LINES = ["The orchard keeper marked the copper latch", "before closing the garden gate."]
PHRASE = "copper latch before closing"
QUESTION = "Explain the wrapped passage. [qa:wrapped-pdf]"
ANSWER = "Exact two-line PDF passage verified."


def search(w, query, expected):
    routes["input_value"](w, "[data-document-search-query]", query)
    routes["choose"](w, "[data-document-search-submit]", "search this project")
    found = w.wait("""if (!document.querySelector('[data-document-search-ready]')) return false;
        const list = [...document.querySelectorAll('[data-document-search-hit]')];
        return {hits:list.map(b=>[b.dataset.documentSearchHit, Number(b.dataset.page)||null,
            Number(b.dataset.startLine), Number(b.dataset.endLine), b.innerText])};""",
        "finished local search")
    hits = found["hits"]
    assert sorted([h[:4] for h in hits]) == sorted([list(h[:4]) for h in expected]), hits
    for doc_id, page, start, _, text in expected:
        assert any(h[:3] == [doc_id, page, start] and text in h[4] for h in hits), hits
    return hits


def assert_preview(w, page, start, lines, filename):
    numbers = list(range(start, start + len(lines)))
    location = f"{filename} · " + (f"page {page} · " if page else "") + f"lines {start}–{numbers[-1]}"
    expected = [[str(number), str(number), text] for number, text in zip(numbers, lines)]
    w.wait(f"""const rows=[...document.querySelectorAll('[data-document-text] [data-document-line]')]
        .map(row=>[row.dataset.documentLine, row.querySelector('[data-document-line-number]')?.textContent,
            row.querySelector('[data-document-line-text]')?.textContent]);
        return document.querySelector('[data-document-location]')?.innerText.trim()==={json.dumps(location)}
            && JSON.stringify(rows)===JSON.stringify({json.dumps(expected)});""",
        "stored filename, page, line numbers and exact body")
    return location


def open_hit(w, doc_id, page, number, text, filename):
    lines = text.split("\n")
    selector = (f'[data-document-search-hit="{doc_id}"][data-start-line="{number}"]'
                f'[data-end-line="{number + len(lines) - 1}"]')
    if page:
        selector += f'[data-page="{page}"]'
    routes["choose"](w, selector, "open the matching passage at its stored location")
    return assert_preview(w, page, number, lines, filename)


def acceptance(binary):
    if not __debug__ or binary.name != "tinker-channels-native-qa" or not binary.is_file():
        raise ValueError("Use the isolated Channels native QA executable with assertions enabled")
    info = plistlib.loads((binary.parent.parent / "Info.plist").read_bytes())
    assert info["CFBundleIdentifier"] == "com.tinker.channels-native-qa"
    evidence = Path(tempfile.mkdtemp(prefix="tinker-tauri-checks-project-document-search-", dir="/private/tmp"))
    profile = Path("/private/tmp") / ("tinker-tauri-channels-preview-document-search-" + uuid.uuid4().hex)
    print("Evidence:", evidence, flush=True)
    pids = []
    with portable["window"](binary, profile, evidence, "import-search-ask", pids) as w:
        before = routes["counts"](profile)
        assert before == [[0, 0], [0, 0]]
        routes["open_settings"](w)
        routes["add_provider"](w, routes["A"], routes["endpoint"](profile, ""), 1)
        channel, = routes["catalog"](w)
        routes["common"]["close_settings"](w)
        routes["select_model"](w, channel["id"], routes["TEXT"])
        baseline = routes["counts"](profile)
        assert baseline == [[2, 0], [0, 0]], baseline

        retained = evidence / "retained-inputs"
        retained.mkdir(mode=0o700)
        paths = [w.directory / name for name in (TXT, MARKDOWN.filename, PDF.filename)]
        paths[0].write_text("QA_UNSELECTED_TOP_87\nQA_UNSELECTED_BOTTOM_76\n" + TEXT_LINE, encoding="utf-8")
        paths[1].write_text("\n".join(MARKDOWN.lines), encoding="utf-8")
        make_pdf = docs["PDF"]["text_pdf"]
        pages = [list(page) for page in docs["PDF"]["PAGES"]]
        pages[1][2:2] = WRAPPED_LINES
        paths[2].write_bytes(make_pdf(pages))
        tasks["create_project"](w, docs["NORTH"])
        docs["open_documents"](w, "library")
        txt = docs["import_document"](w, "fixture-two", TXT)
        md = docs["import_document"](w, MARKDOWN.choice, MARKDOWN.filename)
        pdf = docs["import_document"](w, PDF.choice, PDF.filename)
        north = [(txt, None, 3, 3, TEXT_LINE), (md, None, 2, 2, MARKDOWN.lines[1]),
                 (pdf, 2, 2, 2, PDF.lines[1])]
        wrapped = [(pdf, 2, 3, 4, PHRASE)]
        exact_passage = "\n".join(WRAPPED_LINES)
        first_hits = search(w, QUERY, north)
        docs["foreground"](w)
        w.wait("""const list=document.querySelector('[data-document-search-ready] ul');
            if (!list) return false;
            list.scrollIntoView({block:'nearest', behavior:'instant'});
            const r=list.getBoundingClientRect();
            return !!r.height && list.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));""",
            "visible and unobscured search hits in the owned window")
        results_screenshot = w.command("snapshot")["png"]
        open_hit(w, txt, None, 3, TEXT_LINE, TXT)
        open_hit(w, md, None, 2, MARKDOWN.lines[1], MARKDOWN.filename)
        open_hit(w, pdf, 2, 2, PDF.lines[1], PDF.filename)
        w.close_dialog()

        # 在同一个受控选择器位置放入内容不同的同名 PDF，检验搜索、打开及稍后发送的来源。
        paths[2].rename(retained / ("north-" + PDF.filename))
        paths[2].write_bytes(make_pdf([[WRAPPED_LINES[0]], [WRAPPED_LINES[1], OTHER_LINE]]))
        tasks["create_project"](w, docs["SOUTH"])
        docs["open_documents"](w, "library")
        other = docs["import_document"](w, PDF.choice, PDF.filename)
        assert other != pdf
        south = [(other, 2, 2, 2, OTHER_LINE)]
        second_hits = search(w, QUERY, south)
        open_hit(w, other, 2, 2, OTHER_LINE, PDF.filename)
        search(w, PDF.lines[1], [])
        search(w, PHRASE, [])
        w.close_dialog()

        tasks["select_project"](w, docs["NORTH"], new=True)
        initial_mode = w.wait("return document.querySelector('.task-mode-selector')?.dataset.selected", "draft task mode")
        routes["choose"](w, ".task-mode-selector button[data-mode=search]", "choose the ordinary conversation mode")
        w.wait("return document.querySelector('.task-mode-selector')?.dataset.selected==='search'", "ordinary Search task selected")
        docs["open_documents"](w, "composer")
        search(w, QUERY, north)
        open_hit(w, pdf, 2, 2, PDF.lines[1], PDF.filename)
        w.close_dialog()
        assert not w.js("return !!document.querySelector('[data-document-draft]')")
        docs["open_documents"](w, "composer")
        wrapped_hits = search(w, PHRASE, wrapped)
        location = open_hit(w, pdf, 2, 3, exact_passage, PDF.filename)
        docs["foreground"](w)
        w.wait("""const box=document.querySelector('[data-document-text]');
            if(!box)return false;
            box.scrollIntoView({block:'nearest',behavior:'instant'});
            const r=box.getBoundingClientRect();
            return r.height>0 && box.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));""",
            "visible two-line passage in the owned window")
        passage_screenshot = w.command("snapshot")["png"]
        routes["choose"](w, "[data-document-cite]", "explicitly attach the two matching PDF lines")
        w.wait(f"return document.querySelector('[data-document-draft]')?.innerText.includes({json.dumps(location)})",
               "visible draft for the exact PDF page and line range")
        assert routes["counts"](profile) == baseline
        w.send(QUESTION)
        docs["require_answer"](w, ANSWER)
        routes["check_posts"](profile, [[("completed", 1)], []])
        source = docs["source_row"](w)
        after_send = routes["counts"](profile)
        assert after_send == [[2, 1], [0, 0]], after_send

    for path in paths:
        path.rename(retained / path.name)
    assert all(not path.exists() for path in paths)
    assert w.proc.returncode == 0
    with portable["window"](binary, profile, evidence, "offline-restart", pids) as reopened:
        assert pids[0] != pids[1]
        tasks["select_project"](reopened, docs["NORTH"])
        docs["open_documents"](reopened, "library")
        assert search(reopened, QUERY, north) == first_hits
        open_hit(reopened, pdf, 2, 2, PDF.lines[1], PDF.filename)
        reopened.close_dialog()
        tasks["enter_session"](reopened)
        docs["require_answer"](reopened, ANSWER)
        assert docs["source_row"](reopened) == source
        routes["choose"](reopened, "[data-document-source]", "locate the sent source after restart")
        restored_source = assert_preview(reopened, 2, 3, WRAPPED_LINES, PDF.filename)
        assert restored_source == location
        reopened.close_dialog()
        tasks["select_project"](reopened, docs["SOUTH"])
        docs["open_documents"](reopened, "library")
        assert search(reopened, QUERY, south) == second_hits
        open_hit(reopened, other, 2, 2, OTHER_LINE, PDF.filename)
        search(reopened, PHRASE, [])
        reopened.close_dialog()
        docs["switch_language"](reopened, "zh")
        tasks["select_project"](reopened, docs["NORTH"])
        docs["open_documents"](reopened, "library")
        assert reopened.js("return document.querySelector('[data-document-search-query]').getAttribute('aria-label')") == "搜索资料正文"
        search(reopened, "雪松", [north[0]])
        localized_status = reopened.js("return document.querySelector('[data-document-search-status]').innerText.trim()")
        assert localized_status == "找到 1 个匹配片段", localized_status
        assert routes["counts"](profile) == after_send

    assert reopened.proc.returncode == 0
    assert routes["counts"](profile) == after_send
    report = {"pids": pids, "binarySha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
              "searchResultsScreenshot": results_screenshot, "northHits": first_hits, "southHits": second_hits, "sourceMessage": source,
              "wrappedHits": wrapped_hits, "wrappedQuery": PHRASE, "restoredLines": WRAPPED_LINES,
              "wrappedPreviewScreenshot": passage_screenshot, "wrappedPayloadProbe": ANSWER,
              "restoredCitation": restored_source, "chineseTextSearch": localized_status,
              "retainedSourceSha256": {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in retained.iterdir()},
              "initialTaskMode": initial_mode, "sentTaskMode": "search", "afterDiscovery": baseline, "afterSend": after_send, "afterRestart": routes["counts"](profile),
              "networkScope": "GET and POST accepted by both owned loopback mock listeners; PDF selection probe verified request body",
              "selection": "fixed synthetic file choices in QA host; search, preview, attach and send use the native QA window"}
    rendered = json.dumps(report, indent=2, ensure_ascii=False)
    (evidence / "summary.json").write_text(rendered + "\n", encoding="utf-8")
    print(rendered, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    acceptance(parser.parse_args().binary.resolve(strict=True))
