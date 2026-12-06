#!/usr/bin/env python3
"""The comment check (docs/decisions/0013-lint-gates-for-architecture.md).

  comments.py [--root DIR]

Fails on a code comment that decision 0013 does not keep, and on an
`#[allow(...)]` with no reason. 0013 keeps:

  - a license header at the top of a file;
  - a doc comment on public API: `///` on a `pub` item (or a variant or
    item of a `pub` enum or trait), `//!` in a crate root or a `pub mod`,
    `/** */` before an `export` in JavaScript;
  - a `// SAFETY:` comment right before `unsafe`;
  - a comment that links an issue or RFC (`https://...`) or a decision
    record (`docs/decisions/NNNN`).

Old comments are listed in scripts/lint/allow/comments.txt, and allows whose
reason starts with `ratchet` in scripts/lint/allow/allows.txt. Both lists
only shrink (scripts/lint/ratchet.py). Files: tracked *.rs, *.js, *.mjs and
*.py, except web/vendor/. Python stdlib only.
"""
import io
import re
import subprocess
import sys
import tokenize
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import ratchet

SUFFIXES = {".rs", ".js", ".mjs", ".py"}
SKIP = ("web/vendor/",)
LINK = re.compile(r"https?://\S|docs/decisions/\d{4}")
LICENSE = re.compile(r"SPDX-License-Identifier|Copyright|Licensed under", re.I)
FIX = {
    "comment": "a comment that decision 0013 does not keep; say it in the code instead",
    "doc": "a doc comment on an item that is not `pub`; make the name say it instead",
    "allow": "an allow with no reason; add `reason = \"...\"` to it",
    "ratchet": "a new ratchet allow; fix what the lint names instead",
}
HOW = """
How to fix (docs/decisions/0013-lint-gates-for-architecture.md):
  - A comment explains code that should explain itself. Rename, add a type,
    split a function, or put the invariant in an `expect("...")` message.
    Then delete the comment.
  - 0013 keeps: a license header; a doc comment on public API (`pub`); a
    `// SAFETY:` comment right before `unsafe`; a link to an issue or RFC
    (https://...) or a decision record (docs/decisions/NNNN).
  - Every allow needs a reason: #[allow(lint, reason = "why it is wrong here")].
  - Old cases are listed in scripts/lint/allow/; the lists only shrink. When
    you fix one, delete its line."""


def tracked(root):
    proc = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z", "--cached", "--others", "--exclude-standard"], capture_output=True, check=False
    )
    if proc.returncode == 0 and proc.stdout:
        names = proc.stdout.decode("utf-8").split("\0")
    else:
        names = [p.relative_to(root).as_posix() for p in Path(root).rglob("*") if p.is_file()]
    return sorted(
        n
        for n in names
        if Path(n).suffix in SUFFIXES
        and not n.startswith(SKIP)
        and "node_modules/" not in n
        and (Path(root) / n).is_file()
    )


def rust_lex(text):
    """Comments [(line, end_line, kind, source)] and the code with comments and
    string contents blanked (same lines and columns)."""
    out = list(text)
    comments = []
    i, n, line = 0, len(text), 1

    def blank(a, b):
        for k in range(a, b):
            if out[k] != "\n":
                out[k] = " "

    def is_ident(c):
        return c.isalnum() or c == "_"

    while i < n:
        c = text[i]
        if c == "\n":
            line += 1
            i += 1
        elif text.startswith("//", i):
            j = text.find("\n", i)
            j = n if j < 0 else j
            src = text[i:j]
            kind = "inner" if src.startswith("//!") else (
                "outer" if src.startswith("///") and not src.startswith("////") else "line"
            )
            comments.append((line, line, kind, src.strip()))
            blank(i, j)
            i = j
        elif text.startswith("/*", i):
            depth, j, start = 1, i + 2, line
            while j < n and depth:
                if text.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif text.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    if text[j] == "\n":
                        line += 1
                    j += 1
            src = text[i:j]
            kind = "outer" if src.startswith("/**") and not src.startswith("/**/") else (
                "inner" if src.startswith("/*!") else "line"
            )
            comments.append((start, line, kind, src.strip()))
            blank(i, j)
            i = j
        elif c in "rbc" and (i == 0 or not is_ident(text[i - 1])) and re.match(
            r"(?:r|br|cr)#*\"", text[i:]
        ):
            m = re.match(r"(?:r|br|cr)(#*)\"", text[i:])
            close = '"' + m.group(1)
            j = text.find(close, i + m.end())
            j = n if j < 0 else j + len(close)
            body_start = i + m.end()
            line += text.count("\n", i, j)
            blank(body_start, max(body_start, j - len(close)))
            i = j
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            line += text.count("\n", i, j)
            blank(i + 1, j)
            i = j + 1
        elif c == "'":
            if text.startswith("\\", i + 1):
                j = text.find("'", i + 3 if text[i + 2 : i + 3] in ("'", "\\") else i + 2)
                blank(i + 1, j)
                i = j + 1
            elif i + 2 < n and text[i + 2] == "'":
                blank(i + 1, i + 2)
                i += 3
            else:
                i += 1
        else:
            i += 1
    return comments, "".join(out)


ITEM_PUB = re.compile(r"^\s*pub\s")
PUB_CONTAINER = re.compile(r"\bpub\s+(?:enum|trait)\b")
ALLOW = re.compile(r"#!?\[\s*(?:allow|expect)\s*\(")


def containers(code_lines):
    """For each line, the header text of the innermost `{` block it is in."""
    result, stack, header = [], [], ""
    for text in code_lines:
        result.append(stack[-1] if stack else "")
        for ch in text:
            if ch == "{":
                stack.append(header)
                header = ""
            elif ch == "}":
                if stack:
                    stack.pop()
                header = ""
            elif ch == ";":
                header = ""
            else:
                header += ch
        header += " "
    return result


def next_item(code_lines, after):
    """The index of the first code line after `after` that is not an attribute."""
    k, depth = after + 1, 0
    while k < len(code_lines):
        s = code_lines[k].strip()
        if depth == 0 and not s:
            k += 1
            continue
        if depth == 0 and not s.startswith("#"):
            return k
        depth += s.count("[") - s.count("]")
        depth = max(depth, 0)
        k += 1
    return None


def crate_root(rel):
    p = Path(rel)
    return (
        (p.name in ("lib.rs", "main.rs") and p.parent.name == "src")
        or p.name == "build.rs"
        or p.parent.name in ("tests", "benches", "examples", "bin")
    )


def public_module(root, rel):
    p = Path(rel)
    stem = p.parent.name if p.name == "mod.rs" else p.stem
    src = p.parent.parent if p.name == "mod.rs" else p.parent
    pattern = re.compile(rf"^\s*pub\s+mod\s+{re.escape(stem)}\s*;", re.M)
    for f in (Path(root) / src).glob("*.rs"):
        if pattern.search(f.read_text(encoding="utf-8")):
            return True
    return False


def comment_blocks(comments):
    """Group consecutive line comments of one kind into blocks."""
    blocks = []
    for c in comments:
        if blocks and blocks[-1][-1][1] + 1 == c[0] and blocks[-1][-1][2] == c[2]:
            blocks[-1].append(c)
        else:
            blocks.append([c])
    return blocks


def leading_header(blocks, code_lines):
    if not blocks:
        return None
    first = blocks[0]
    before = "".join(code_lines[: first[0][0] - 1]).strip()
    return first if not before and any(LICENSE.search(c[3]) for c in first) else None


def rust_check(root, rel, text):
    comments, code = rust_lex(text)
    code_lines = code.split("\n")
    found = []
    blocks = comment_blocks(comments)
    header = leading_header(blocks, code_lines)
    owners = containers(code_lines)
    for block in blocks:
        if block is header or any(LINK.search(c[3]) for c in block):
            continue
        kind = block[0][2]
        if kind == "inner":
            if crate_root(rel) or public_module(root, rel):
                continue
            found += [(rel, c[3], c[0], "doc") for c in block]
            continue
        if kind == "line" and block[0][3].startswith("// SAFETY:"):
            k = next_item(code_lines, block[-1][1] - 1)
            if k is not None and "unsafe" in code_lines[k]:
                continue
        if kind == "outer":
            k = next_item(code_lines, block[-1][1] - 1)
            if k is not None and (
                ITEM_PUB.match(code_lines[k]) or PUB_CONTAINER.search(owners[k])
            ):
                continue
            found += [(rel, c[3], c[0], "doc") for c in block]
            continue
        found += [(rel, c[3], c[0], "comment") for c in block]
    allows, ratchets = [], []
    for m in ALLOW.finditer(code):
        depth, j = 0, m.end() - 1
        while j < len(code):
            depth += {"(": 1, ")": -1}.get(code[j], 0)
            if depth == 0:
                break
            j += 1
        end = code.find("]", j)
        attr = text[m.start() : (j if end < 0 else end) + 1]
        line = code.count("\n", 0, m.start()) + 1
        if not re.search(r"\breason\s*=", attr):
            allows.append((rel, " ".join(attr.split()), line, "allow"))
        elif re.search(r"reason\s*=\s*\"ratchet", attr):
            k = next_item(code_lines, code.count("\n", 0, j))
            item = " ".join(code_lines[k].split()) if k is not None else ""
            name = re.search(r"\bfn\s+\w+", item)
            ratchets.append((rel, name.group(0) if name else item, line, "ratchet"))
    return found + allows, ratchets


def js_lex(text, strings=None):
    """Comments [(line, kind, source, offset)] in JavaScript; string spans go to `strings`."""
    comments = []
    i, n, line = 0, len(text), 1
    prev = ""
    templates = []
    regex_before = set("(,=:[!&|?{};+-*%<>~^")
    keywords = ("return", "typeof", "case", "do", "else", "in", "of", "new", "delete",
                "void", "throw", "yield", "await")
    code_since = []
    while i < n:
        c = text[i]
        if c == "\n":
            line += 1
            i += 1
        elif c.isspace():
            i += 1
        elif text.startswith("//", i):
            j = text.find("\n", i)
            j = n if j < 0 else j
            comments.append((line, "line", text[i:j].strip(), i))
            i = j
        elif text.startswith("/*", i):
            j = text.find("*/", i + 2)
            j = n if j < 0 else j + 2
            kind = "doc" if text.startswith("/**", i) else "line"
            comments.append((line, kind, text[i:j].strip(), i))
            line += text.count("\n", i, j)
            i = j
        elif c in "'\"":
            j = i + 1
            while j < n and text[j] != c and text[j] != "\n":
                j += 2 if text[j] == "\\" else 1
            if strings is not None:
                strings.append((i, j + 1))
            prev = "a"
            i = j + 1
        elif c == "`" or (c == "}" and templates and templates[-1] == 0):
            if c == "}":
                templates.pop()
            j = i + 1
            while j < n and text[j] != "`":
                if text[j] == "\\":
                    j += 2
                    continue
                if text.startswith("${", j):
                    break
                if text[j] == "\n":
                    line += 1
                j += 1
            if text.startswith("${", j):
                templates.append(0)
                i = j + 2
                prev = "("
            else:
                i = j + 1
                prev = "a"
        elif c == "/":
            word = re.search(r"(\w+)\s*$", text[max(0, i - 20) : i])
            if prev in regex_before or prev == "" or (word and word.group(1) in keywords and prev.isalpha()):
                j, cls = i + 1, False
                while j < n and text[j] != "\n":
                    if text[j] == "\\":
                        j += 2
                        continue
                    if text[j] == "[":
                        cls = True
                    elif text[j] == "]":
                        cls = False
                    elif text[j] == "/" and not cls:
                        break
                    j += 1
                i = j + 1
                prev = "a"
            else:
                prev = "/"
                i += 1
        else:
            if templates:
                if c == "{":
                    templates[-1] += 1
                elif c == "}":
                    templates[-1] -= 1
            prev = c
            i += 1
    return comments


def js_check(rel, text):
    found = []
    comments = js_lex(text)
    first_code = re.search(r"\S", re.sub(r"//[^\n]*|/\*.*?\*/", lambda m: " " * len(m.group(0)), text, flags=re.S))
    for line, kind, src, at in comments:
        if LINK.search(src):
            continue
        if LICENSE.search(src) and (first_code is None or at < first_code.start()):
            continue
        if kind == "doc":
            rest = text[at + len(src) :].lstrip()
            if rest.startswith("export "):
                continue
            found += [(rel, part.strip(), line + k, "doc") for k, part in enumerate(src.split("\n"))]
            continue
        found += [(rel, part.strip(), line + k, "comment") for k, part in enumerate(src.split("\n"))]
    return found


def py_check(rel, text):
    found = []
    try:
        tokens = list(tokenize.generate_tokens(io.StringIO(text).readline))
    except (tokenize.TokenError, SyntaxError):
        return [(rel, "the file does not tokenize", 1, "comment")]
    code_seen = False
    for tok in tokens:
        if tok.type == tokenize.COMMENT:
            src = tok.string.strip()
            line = tok.start[0]
            if line == 1 and src.startswith("#!"):
                continue
            if LINK.search(src) or (not code_seen and LICENSE.search(src)):
                continue
            found.append((rel, src, line, "comment"))
        elif tok.type not in (tokenize.NL, tokenize.NEWLINE, tokenize.ENCODING, tokenize.INDENT,
                              tokenize.DEDENT, tokenize.ENDMARKER):
            code_seen = True
    return found


def collect(root):
    found, ratchets = [], []
    for rel in tracked(root):
        text = (Path(root) / rel).read_text(encoding="utf-8")
        suffix = Path(rel).suffix
        if suffix == ".rs":
            f, r = rust_check(root, rel, text)
            found += f
            ratchets += r
        elif suffix in (".js", ".mjs"):
            found += js_check(rel, text)
        else:
            found += py_check(rel, text)
    return found, ratchets


def main(argv):
    sys.stdout.reconfigure(encoding="utf-8")
    root = Path(argv[argv.index("--root") + 1]) if "--root" in argv else Path(__file__).resolve().parents[2]
    root = root.resolve()
    found, ratchets = collect(root)
    reasons = [f for f in found if f[3] == "allow"]
    comments = [(p, t, line, FIX[why]) for p, t, line, why in found if why != "allow"]
    errors = [f"{p}:{line}: {FIX['allow']}: {text}" for p, text, line, _ in reasons]
    errors += ratchet.check(root, "comments", comments)
    errors += ratchet.check(root, "allows", [(p, t, line, FIX[why]) for p, t, line, why in ratchets])
    if errors:
        print("\n".join(errors))
        print(HOW)
        print(f"comment check: {len(errors)} problem(s)")
        return 1
    print(f"comment check ok: {len(comments)} allowlisted comments, {len(ratchets)} ratchet allows")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
