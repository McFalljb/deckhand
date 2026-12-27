"""Fail-closed transcript sanitizer for agent evals.

Redacts secrets of every known kind — including keys split across line breaks (\n / \r\n)
and keys embedded inside filenames / image names — BEFORE any transcript is kept on disk.
If sanitization fails or any secret remains after sanitization, NO transcript is kept.
"""
from __future__ import annotations

import os
import re
import uuid
from typing import Any, Callable, Iterable, NamedTuple

REDACTED = "[REDACTED]"

# Number of fsync calls performed by this module (1 per persisted transcript).
SYNC_COUNT = 0


class SanitizationError(Exception):
    """Raised when transcript sanitization fails; guarantees no output file is kept."""


def _write_all(fd: int, data: bytes) -> None:
    """Write every byte to fd, looping across partial writes and failing on 0-byte writes."""
    view = memoryview(data)
    written = 0
    while written < len(view):
        n = os.write(fd, view[written:])
        if n <= 0:
            raise OSError("short write: os.write returned 0 bytes")
        written += n


class _Normalized(NamedTuple):
    """Offset-mapped normalized view of raw text."""

    text: str
    starts: list[int]
    ends: list[int]

    def raw_span(self, start: int, end: int) -> tuple[int, int]:
        if start >= end or not self.text:
            return 0, 0
        return self.starts[start], self.ends[end - 1]


_ANSI_CSI_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
_INVISIBLE_CHARS = frozenset("\u200b\u200c\u200d\u2060\ufeff\u00ad")
_IMAGE_EXT_TAIL_RE = re.compile(r"\.(?:png|jpe?g|webp|gif|bmp|tiff?|svg|ico|heic|pdf)$", re.IGNORECASE)
_SAFE_CONTEXT_VALUES = frozenset({"", REDACTED, REDACTED[:-1], "null", "none", "true", "false", "bearer", "basic", "token"})

# Purely syntactic structural line starts (never case, digit, or word-list heuristics).
_STRUCTURAL_LINE_START_RE = re.compile(
    r"(?:"
    r"\n"
    r"|[A-Za-z_][A-Za-z0-9_.-]*[ \t]*:[ \t]"
    r"|[\"'][^\"'\n]+[\"'][ \t]*:"
    r"|[A-Za-z_][A-Za-z0-9_.-]*=(?!=)\S"
    r"|[A-Za-z][A-Za-z0-9+.-]*://"
    r"|--[A-Za-z0-9]"
    r"|-----(?:BEGIN|END) "
    r")"
)


def _normalize(text: str) -> _Normalized:
    """Single offset-mapped normalization primitive for both sanitizer and independent verifier.

    - Strips ANSI CSI escapes and invisible/non-whitespace control characters.
    - Removes escaped line continuations (`\\` + LF/CRLF/CR + optional indentation).
    - Normalizes LF, CRLF, CR and surrounding indentation/spaces to `\\n` (single break)
      or `\\n\\n` (blank-line structural separator).
    - Preserves single ordinary spaces (`" "`) as word boundaries while normalizing repeated
      horizontal whitespace / tabs (`[ \\t]{2,}` or `\\t`) to `\\t` (soft break).
    """
    filtered: list[tuple[str, int]] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == "\x1b":
            m = _ANSI_CSI_RE.match(text, i)
            if m:
                i = m.end()
                continue
        if ch in _INVISIBLE_CHARS or (ord(ch) < 32 and ch not in ("\t", "\n", "\r")) or ord(ch) == 127:
            i += 1
            continue
        filtered.append((ch, i))
        i += 1

    out_chars: list[str] = []
    out_starts: list[int] = []
    out_ends: list[int] = []
    def emit(c: str, s: int, e: int) -> None:
        out_chars.append(c)
        out_starts.append(s)
        out_ends.append(e)

    m_len = len(filtered)
    k = 0
    while k < m_len:
        ch, orig_pos = filtered[k]
        # Escaped line break (`\` + LF/CRLF/CR) plus optional continuation indentation.
        if ch == "\\" and k + 1 < m_len and filtered[k + 1][0] in ("\r", "\n"):
            k += 1
            if k + 1 < m_len and filtered[k][0] == "\r" and filtered[k + 1][0] == "\n":
                k += 2
            else:
                k += 1
            while k < m_len and filtered[k][0] in (" ", "\t"):
                k += 1
            continue

        # Whitespace run (spaces, tabs, CR, LF).
        if ch in (" ", "\t", "\r", "\n"):
            run_start_orig = orig_pos
            breaks = 0
            j = k
            while j < m_len and filtered[j][0] in (" ", "\t", "\r", "\n"):
                c = filtered[j][0]
                if c == "\r":
                    breaks += 1
                    j += 2 if (j + 1 < m_len and filtered[j + 1][0] == "\n") else 1
                elif c == "\n":
                    breaks += 1
                    j += 1
                else:
                    j += 1
            run_end_orig = filtered[j - 1][1] + 1
            if breaks >= 2:
                emit("\n", run_start_orig, run_end_orig)
                emit("\n", run_start_orig, run_end_orig)
            elif breaks == 1:
                emit("\n", run_start_orig, run_end_orig)
            elif j - k == 1 and ch == " ":
                emit(" ", run_start_orig, run_end_orig)
            else:
                emit("\t", run_start_orig, run_end_orig)
            k = j
            continue

        emit(ch, orig_pos, orig_pos + 1)
        k += 1

    return _Normalized("".join(out_chars), out_starts, out_ends)


def _is_soft_break(norm_text: str, pos: int) -> bool:
    """True when norm_text[pos] is a token-internal soft break (`\\t` or non-structural `\\n`)."""
    ch = norm_text[pos]
    if ch not in ("\n", "\t"):
        return False
    nxt = pos + 1
    if nxt >= len(norm_text):
        return False
    return _STRUCTURAL_LINE_START_RE.match(norm_text, nxt) is None


def _iter_compacted_chunks(norm: _Normalized) -> Iterable[tuple[str, list[int]]]:
    """Yield (compacted_text, norm_indices) chunks split on hard boundaries (single space or structural breaks).

    Compacts soft breaks (`\\n` / `\\t`) inside candidate tokens without compacting globally across prose/headers.
    """
    s = norm.text
    n = len(s)
    chars: list[str] = []
    idxs: list[int] = []
    i = 0
    while i < n:
        ch = s[i]
        if ch == " ":
            if chars:
                yield "".join(chars), idxs
                chars = []
                idxs = []
            i += 1
            continue
        if ch in ("\n", "\t"):
            if _is_soft_break(s, i):
                i += 1
                continue
            if chars:
                yield "".join(chars), idxs
                chars = []
                idxs = []
            i += 1
            continue
        chars.append(ch)
        idxs.append(i)
        i += 1
    if chars:
        yield "".join(chars), idxs


def _scan_candidate_value(
    norm_text: str,
    start: int,
    char_re: re.Pattern[str],
    *,
    stop_char: str | None = None,
    allow_single_space: bool = False,
    allow_space_after_semicolon: bool = False,
) -> tuple[str, int]:
    """Scan a candidate value from norm_text[start:], compacting soft breaks inside the value."""
    n = len(norm_text)
    i = start
    chars: list[str] = []
    last_end = start
    while i < n:
        ch = norm_text[i]
        if stop_char is not None and ch == stop_char:
            return "".join(chars), i
        if ch in ("\n", "\t"):
            if stop_char is not None:
                # Inside an explicitly delimited value (quotes or URL user:pass@), do not span blank lines.
                if ch == "\n" and i + 1 < n and norm_text[i + 1] == "\n":
                    break
                i += 1
                continue
            if _is_soft_break(norm_text, i):
                nxt = i + 1
                if nxt < n and char_re.match(norm_text[nxt]):
                    i = nxt
                    continue
            break
        if ch == " ":
            if allow_single_space or (allow_space_after_semicolon and chars and chars[-1] == ";"):
                chars.append(ch)
                i += 1
                last_end = i
                continue
            break
        if char_re.match(ch):
            chars.append(ch)
            i += 1
            last_end = i
            continue
        break
    return "".join(chars), last_end


_ANCHOR_NAME_CHAR = frozenset("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-")


def _join_split_anchor_names(norm: _Normalized) -> _Normalized:
    """Offset-mapped view joining a single line break inside a split header/env/JSON key name."""
    s = norm.text
    n = len(s)
    if "\n" not in s:
        return norm
    out_chars: list[str] = []
    out_starts: list[int] = []
    out_ends: list[int] = []
    i = 0
    changed = False
    while i < n:
        if (
            s[i] == "\n"
            and i > 0
            and i + 1 < n
            and s[i - 1] in _ANCHOR_NAME_CHAR
            and s[i + 1] in _ANCHOR_NAME_CHAR
        ):
            # Reject if this segment already contains an unbracketed key/value separator (`=` or `:<ws|quote>`),
            # while allowing timestamps like `[12:34]` or `12:34:56` before the key name.
            b = i - 1
            ident_before = 0
            while b >= 0 and s[b] in _ANCHOR_NAME_CHAR:
                ident_before += 1
                b -= 1
            has_prev_sep = False
            while b >= 0 and s[b] not in ("\n", ",", "{", ";", "(", "]"):
                if s[b] == "=":
                    has_prev_sep = True
                    break
                if s[b] == ":" and b + 1 < n and s[b + 1] in (" ", "\t", '"', "'"):
                    has_prev_sep = True
                    break
                b -= 1

            # Require the remainder on the next line to be an identifier immediately followed by `:` or `=`.
            f = i + 1
            while f < n and s[f] in _ANCHOR_NAME_CHAR:
                f += 1
            ident_after = f - (i + 1)
            while f < n and s[f] in (" ", "\t", '"', "'", "\\"):
                f += 1
            leads_to_sep = f < n and s[f] in (":", "=")

            if not has_prev_sep and leads_to_sep and ident_before + ident_after <= 64:
                changed = True
                i += 1
                continue
        out_chars.append(s[i])
        out_starts.append(norm.starts[i])
        out_ends.append(norm.ends[i])
        i += 1
    if not changed:
        return norm
    return _Normalized("".join(out_chars), out_starts, out_ends)


def _scan_quoted_body(
    norm_text: str,
    start: int,
    quote: str,
    *,
    escaped: bool = False,
    allow_single_space: bool = True,
) -> tuple[str, int, bool]:
    """Scan inside a quoted or escaped-quoted span across soft breaks, stopping on blank lines."""
    n = len(norm_text)
    i = start
    chars: list[str] = []
    last_end = start
    while i < n:
        if escaped and norm_text[i] == "\\" and i + 1 < n and norm_text[i + 1] == quote:
            return "".join(chars), i, True
        ch = norm_text[i]
        if not escaped and ch == quote:
            return "".join(chars), i, True
        if ch in ("\n", "\t"):
            if ch == "\n" and i + 1 < n and norm_text[i + 1] == "\n":
                break
            i += 1
            continue
        if ch == " ":
            if allow_single_space or (chars and chars[-1] == ";"):
                chars.append(ch)
                i += 1
                last_end = i
                continue
            break
        chars.append(ch)
        i += 1
        last_end = i
    return "".join(chars), last_end, False


def _scan_cookie_value(
    norm_text: str,
    start: int,
    char_re: re.Pattern[str],
) -> tuple[str, int, int]:
    """Scan a Cookie header/field value, supporting whole-quoted, escaped-quoted, truncated, and key=\"quoted\" pairs."""
    n = len(norm_text)
    if start < n:
        if norm_text[start] == "\\" and start + 1 < n and norm_text[start + 1] in ('"', "'"):
            quote = norm_text[start + 1]
            val_start = start + 2
            val, val_end, closed = _scan_quoted_body(norm_text, val_start, quote, escaped=True, allow_single_space=True)
            if closed:
                return val, val_start, val_end
            val, val_end, _ = _scan_quoted_body(norm_text, val_start, quote, escaped=True, allow_single_space=False)
            return val, val_start, val_end
        if norm_text[start] in ('"', "'"):
            quote = norm_text[start]
            val_start = start + 1
            val, val_end, closed = _scan_quoted_body(norm_text, val_start, quote, escaped=False, allow_single_space=True)
            if closed:
                return val, val_start, val_end
            # Truncated quoted cookie without closing quote: fail closed on cookie tokens (no arbitrary prose).
            val, val_end, _ = _scan_quoted_body(norm_text, val_start, quote, escaped=False, allow_single_space=False)
            return val, val_start, val_end

    i = start
    chars: list[str] = []
    last_end = start
    while i < n:
        ch = norm_text[i]
        if chars and chars[-1] == "=" and (
            ch in ('"', "'")
            or (ch == "\\" and i + 1 < n and norm_text[i + 1] in ('"', "'"))
        ):
            escaped = ch == "\\"
            quote = norm_text[i + 1] if escaped else ch
            opener_len = 2 if escaped else 1
            chars.append(norm_text[i : i + opener_len])
            i += opener_len
            last_end = i
            inner, inner_end, closed = _scan_quoted_body(norm_text, i, quote, escaped=escaped, allow_single_space=True)
            chars.append(inner)
            if closed:
                chars.append(norm_text[inner_end : inner_end + opener_len])
                i = inner_end + opener_len
                last_end = i
                continue
            # Truncated key="... value: keep fail-closed scan up to inner_end (without prose spaces).
            inner2, inner_end2, _ = _scan_quoted_body(norm_text, i, quote, escaped=escaped, allow_single_space=False)
            chars[-1] = inner2
            last_end = inner_end2
            break
        if ch in ("\n", "\t"):
            if _is_soft_break(norm_text, i):
                nxt = i + 1
                if nxt < n and char_re.match(norm_text[nxt]):
                    i = nxt
                    continue
            break
        if ch == " ":
            if chars and chars[-1] == ";":
                chars.append(ch)
                i += 1
                last_end = i
                continue
            break
        if char_re.match(ch):
            chars.append(ch)
            i += 1
            last_end = i
            continue
        break
    return "".join(chars), start, last_end


def _is_safe_context_value(val: str) -> bool:
    low = val.lower()
    return (
        not val
        or val == REDACTED
        or low in _SAFE_CONTEXT_VALUES
        or val.startswith(REDACTED[:-1])
    )


# High-signal provider/token shapes: (kind, pattern, need_non_alnum_boundary).
# Unique multi-char prefixes match directly inside filenames/image names; shorter prefixes
# (`sk-`, `hf_`, `npm_`) verify a non-alphanumeric boundary in the normalized view before compaction.
_SHAPE_PATTERNS: tuple[tuple[str, re.Pattern[str], bool], ...] = (
    ("anthropic", re.compile(r"sk-ant-[A-Za-z0-9_-]{8,}"), False),
    ("openai_proj", re.compile(r"sk-proj-[A-Za-z0-9_-]{8,}"), False),
    ("openai", re.compile(r"sk-(?=[A-Za-z0-9_-]*[0-9A-Z])[A-Za-z0-9_-]{10,}"), True),
    ("github_pat", re.compile(r"github_pat_[A-Za-z0-9_]{20,}"), False),
    ("github", re.compile(r"gh[pousr]_[A-Za-z0-9_-]{8,}"), False),
    ("aws", re.compile(r"(?:AKIA|ASIA)[A-Z0-9]{12,}"), False),
    ("google", re.compile(r"AIza[A-Za-z0-9_-]{8,}"), False),
    ("slack", re.compile(r"xox[abprs]-[A-Za-z0-9_-]{8,}"), False),
    ("stripe", re.compile(r"[rs]k_(?:live|test)_[A-Za-z0-9]{8,}"), False),
    ("gitlab", re.compile(r"glpat-[A-Za-z0-9_-]{16,}"), False),
    ("huggingface", re.compile(r"hf_[A-Za-z0-9]{16,}"), True),
    ("npm", re.compile(r"npm_[A-Za-z0-9]{16,}"), True),
    ("pypi", re.compile(r"pypi-[A-Za-z0-9_-]{16,}"), False),
    ("jwt", re.compile(r"eyJ[A-Za-z0-9_-]{6,}(?:\.[A-Za-z0-9_-]{4,})+"), False),
)

# Multi-line private key PEM blocks (complete or truncated after BEGIN mark), matched on normalized text.
_PEM_COMPLETE_RE = re.compile(
    r"-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY(?: BLOCK)?-----"
)
_PEM_TRUNCATED_RE = re.compile(
    r"-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----(?:\n(?:[A-Za-z0-9+/=]{16,}|(?:Proc-Type|DEK-Info): [^\n]+))+"
)

_SECRET_NAME = (
    r"(?:deckhand_(?:control_|claude_|mod_)?token"
    r"|passw(?:or)?d|passphrase|secret|token"
    r"|(?:api|access|private|secret|stripe|master|encryption|signing)[_-]?key"
    r"|credentials?|auth(?:orization)?)"
)

_BARE_VAL_CHAR_RE = re.compile(r"[^\s\"'`,;}{)\]]")
_CLI_VAL_CHAR_RE = re.compile(r"[^\s\"'`]")
_CURL_VAL_CHAR_RE = re.compile(r"[^\s\"']")
_BEARER_CHAR_RE = re.compile(r"[A-Za-z0-9._~+/=-]")
_URL_PASS_CHAR_RE = re.compile(r"[^\s/?#\"'`<>\\,;&@]")
_URL_QUERY_CHAR_RE = re.compile(r"[^&#\s\"'<>]")
_COOKIE_CHAR_RE = re.compile(r"[^\s\"'`]")
_ANY_CHAR_RE = re.compile(r".")

# Contextual anchor rules: (kind, anchor_re, char_re, min_len).
_CONTEXT_ANCHORS: tuple[tuple[str, re.Pattern[str], re.Pattern[str], int], ...] = (
    ("auth_header", re.compile(r"(?i)\b(?:authorization|x-[a-z0-9-]*(?:key|token|secret|auth[a-z-]*))\s*:\s*(?:(?:bearer|basic|token)\s+)?"), _BARE_VAL_CHAR_RE, 6),
    ("cookie", re.compile(r"(?i)\bcookie\\?[\"']?\s*:\s*"), _COOKIE_CHAR_RE, 6),
    ("url_creds", re.compile(r"(?i)[a-z][a-z0-9+.-]*://[^\s/:?#\"'`<>\\,;&]+:"), _URL_PASS_CHAR_RE, 3),
    ("url_query", re.compile(r"(?i)[?&](?:[a-z0-9_.-]*(?:token|key|secret|password|auth)[a-z0-9_.-]*)="), _URL_QUERY_CHAR_RE, 4),
    ("kv_quoted", re.compile(rf"(?i)\b{_SECRET_NAME}[\"']?\s*[:=]\s*([\"'])"), _ANY_CHAR_RE, 4),
    ("kv_bare", re.compile(rf"(?i)\b{_SECRET_NAME}\s*[:=]\s*"), _BARE_VAL_CHAR_RE, 4),
    ("cli_flag", re.compile(rf"(?i)--(?:[a-z0-9]+[-_])*{_SECRET_NAME}(?:=|\s+)"), _CLI_VAL_CHAR_RE, 4),
    ("curl_user", re.compile(r"(?i)\b(?:curl|wget)\b[^\n;|&]*?(?:-u|--user)(?:=|\s+)[\"']?"), _CURL_VAL_CHAR_RE, 5),
    ("bearer", re.compile(r"(?i)\b(?:bearer|basic)\s+"), _BEARER_CHAR_RE, 8),
)


def _strip_image_ext(span_text: str) -> int:
    """If a dot-containing token (like JWT) accidentally swallowed '.png', return trimmed length."""
    m = _IMAGE_EXT_TAIL_RE.search(span_text)
    if m:
        return m.start()
    return len(span_text)


def _merge_spans(spans: list[tuple[int, int]]) -> list[tuple[int, int]]:
    if not spans:
        return []
    ordered = sorted(spans)
    merged: list[tuple[int, int]] = [ordered[0]]
    for start, end in ordered[1:]:
        prev_s, prev_e = merged[-1]
        if start <= prev_e:
            if end > prev_e:
                merged[-1] = (prev_s, end)
        else:
            merged.append((start, end))
    return merged


def _scan_contextual_anchors_view(
    norm: _Normalized,
    anchors: tuple[tuple[str, re.Pattern[str], re.Pattern[str], int], ...],
) -> list[tuple[int, int, str]]:
    """Match contextual anchors in a single normalized view and map candidate values back to raw spans."""
    found: list[tuple[int, int, str]] = []
    nt = norm.text
    n = len(nt)
    for kind, anchor_re, char_re, min_len in anchors:
        for m in anchor_re.finditer(nt):
            val_start = m.end()
            if val_start >= n:
                continue
            if kind == "kv_quoted":
                quote = m.group(1)
                val, val_end = _scan_candidate_value(nt, val_start, char_re, stop_char=quote, allow_single_space=True)
                if val_end >= n or nt[val_end] != quote:
                    continue
            elif kind == "url_creds":
                val, val_end = _scan_candidate_value(nt, val_start, char_re, stop_char="@")
                if val_end >= n or nt[val_end] != "@" or len(val) > 128:
                    continue
            elif kind == "cookie":
                val, val_start, val_end = _scan_cookie_value(nt, val_start, char_re)
            else:
                val, val_end = _scan_candidate_value(nt, val_start, char_re)

            if len(val) < min_len or val_end <= val_start:
                continue
            if kind == "curl_user":
                if ":" not in val:
                    continue
                user_part, pass_part = val.split(":", 1)
                if not user_part or len(pass_part) < 3 or _is_safe_context_value(pass_part):
                    continue
            if _is_safe_context_value(val):
                continue

            raw_s, raw_e = norm.raw_span(val_start, val_end)
            if raw_e > raw_s:
                found.append((raw_s, raw_e, kind))
    return found


def _scan_contextual_anchors(
    norm: _Normalized,
    anchors: tuple[tuple[str, re.Pattern[str], re.Pattern[str], int], ...],
) -> list[tuple[int, int, str]]:
    """Match contextual anchors in norm and iteratively in split-anchor-name views until convergence."""
    found = _scan_contextual_anchors_view(norm, anchors)
    cur = norm
    for _ in range(16):
        nxt = _join_split_anchor_names(cur)
        if nxt is cur:
            break
        found.extend(_scan_contextual_anchors_view(nxt, anchors))
        cur = nxt
    return found


def _scan_provider_patterns(
    raw_text: str,
    norm: _Normalized,
    patterns: tuple[tuple[str, re.Pattern[str], bool], ...],
) -> list[tuple[int, int, str]]:
    """Run provider patterns over token-compacted chunks and map matches back to raw spans."""
    found: list[tuple[int, int, str]] = []
    for chunk_text, norm_idxs in _iter_compacted_chunks(norm):
        for kind, pat, need_boundary in patterns:
            for m in pat.finditer(chunk_text):
                n_s = norm_idxs[m.start()]
                if need_boundary and n_s > 0 and norm.text[n_s - 1].isalnum():
                    continue
                raw_s = norm.starts[n_s]
                raw_e = norm.ends[norm_idxs[m.end() - 1]]
                trim = _strip_image_ext(raw_text[raw_s:raw_e])
                if trim > 0:
                    found.append((raw_s, raw_s + trim, kind))
    return found


def _scan_extra_and_paths(
    raw_text: str,
    norm: _Normalized,
    extra_secrets: Iterable[str],
    scrub_paths: Iterable[str],
) -> list[tuple[int, int, str]]:
    found: list[tuple[int, int, str]] = []
    extra_pats: list[re.Pattern[str]] = []
    for sec in extra_secrets:
        if not isinstance(sec, str) or len(sec) < 4:
            continue
        for m in re.finditer(re.escape(sec), raw_text):
            found.append((m.start(), m.end(), "extra_secret"))
        sec_norm = re.sub(r"[\n\t]+", "", _normalize(sec).text)
        if len(sec_norm) >= 4:
            extra_pats.append(re.compile(re.escape(sec_norm)))
    if extra_pats:
        for chunk_text, norm_idxs in _iter_compacted_chunks(norm):
            for sec_pat in extra_pats:
                for m in sec_pat.finditer(chunk_text):
                    raw_s = norm.starts[norm_idxs[m.start()]]
                    raw_e = norm.ends[norm_idxs[m.end() - 1]]
                    if raw_e > raw_s:
                        found.append((raw_s, raw_e, "extra_secret"))
    for p in scrub_paths:
        if isinstance(p, str) and len(p) >= 2:
            for m in re.finditer(re.escape(p), raw_text):
                found.append((m.start(), m.end(), "local_path"))
    return found


def _collect_secret_spans(
    text: str,
    *,
    extra_secrets: Iterable[str] = (),
    scrub_paths: Iterable[str] = (),
) -> list[tuple[int, int, str]]:
    """Find all (start, end, kind) spans of secrets in text using the single normalized view."""
    norm = _normalize(text)
    if not norm.text:
        return []
    found: list[tuple[int, int, str]] = []
    for pat in (_PEM_COMPLETE_RE, _PEM_TRUNCATED_RE):
        for m in pat.finditer(norm.text):
            raw_s, raw_e = norm.raw_span(m.start(), m.end())
            if raw_e > raw_s:
                found.append((raw_s, raw_e, "private_key"))
    found.extend(_scan_provider_patterns(text, norm, _SHAPE_PATTERNS))
    found.extend(_scan_contextual_anchors(norm, _CONTEXT_ANCHORS))
    found.extend(_scan_extra_and_paths(text, norm, extra_secrets, scrub_paths))
    return found


def find_secrets(
    text: str,
    *,
    extra_secrets: Iterable[str] = (),
    scrub_paths: Iterable[str] = (),
) -> list[dict[str, Any]]:
    """Return every detected secret span in text."""
    if not isinstance(text, str):
        raise SanitizationError("input to find_secrets must be str")
    spans = _collect_secret_spans(text, extra_secrets=extra_secrets, scrub_paths=scrub_paths)
    return [{"start": s, "end": e, "kind": k} for s, e, k in spans]


# Independent second-line verifier patterns (never calls _collect_secret_spans or find_secrets).
_INDEP_PROVIDER_PATTERNS: tuple[tuple[str, re.Pattern[str], bool], ...] = (
    ("provider", re.compile(
        r"(?:"
        r"sk-ant-[A-Za-z0-9_-]{8,}"
        r"|sk-proj-[A-Za-z0-9_-]{8,}"
        r"|github_pat_[A-Za-z0-9_]{20,}"
        r"|gh[pousr]_[A-Za-z0-9_-]{8,}"
        r"|(?:AKIA|ASIA)[A-Z0-9]{12,}"
        r"|AIza[A-Za-z0-9_-]{8,}"
        r"|xox[abprs]-[A-Za-z0-9_-]{8,}"
        r"|[rs]k_(?:live|test)_[A-Za-z0-9]{8,}"
        r"|glpat-[A-Za-z0-9_-]{16,}"
        r"|pypi-[A-Za-z0-9_-]{16,}"
        r"|eyJ[A-Za-z0-9_-]{6,}(?:\.[A-Za-z0-9_-]{4,})+"
        r")"
    ), False),
    ("provider_bounded", re.compile(
        r"(?:"
        r"sk-(?=[A-Za-z0-9_-]*[0-9A-Z])[A-Za-z0-9_-]{10,}"
        r"|hf_[A-Za-z0-9]{16,}"
        r"|npm_[A-Za-z0-9]{16,}"
        r")"
    ), True),
)
_INDEP_PEM_RE = re.compile(r"-----BEGIN\s+[A-Z ]*PRIVATE\s+KEY")
_INDEP_CONTEXT_ANCHORS: tuple[tuple[str, re.Pattern[str], re.Pattern[str], int], ...] = (
    ("auth_header", re.compile(r"(?i)\b(?:authorization|x-[a-z0-9-]*(?:key|token|secret|auth[a-z-]*))\s*:\s*(?:(?:bearer|basic|token)\s+)?"), _BARE_VAL_CHAR_RE, 6),
    ("cookie", re.compile(r"(?i)\bcookie\\?[\"']?\s*:\s*"), _COOKIE_CHAR_RE, 6),
    ("url_creds", re.compile(r"(?i)[a-z][a-z0-9+.-]*://[^\s/:?#\"'`<>\\,;&]+:"), _URL_PASS_CHAR_RE, 3),
    ("url_query", re.compile(r"(?i)[?&][a-z0-9_.-]*(?:token|key|secret|password|auth)[a-z0-9_.-]*="), _URL_QUERY_CHAR_RE, 4),
    ("kv_quoted", re.compile(rf"(?i)\b{_SECRET_NAME}\s*[\"']?\s*[:=]\s*([\"'])"), _ANY_CHAR_RE, 4),
    ("kv_bare", re.compile(rf"(?i)\b{_SECRET_NAME}\s*[:=]\s*"), _BARE_VAL_CHAR_RE, 4),
    ("cli_flag", re.compile(rf"(?i)--(?:[a-z0-9]+[-_])*{_SECRET_NAME}(?:=|\s+)"), _CLI_VAL_CHAR_RE, 4),
    ("curl_user", re.compile(r"(?i)\b(?:curl|wget)\b[^\n;|&]*?(?:-u|--user)(?:=|\s+)[\"']?"), _CURL_VAL_CHAR_RE, 5),
    ("bearer", re.compile(r"(?i)\b(?:bearer|basic)\s+"), _BEARER_CHAR_RE, 8),
)
_FRAGMENT_SPLIT_RE = re.compile(
    r"(?:\\?(?:\r\n|\r|\n)|[ \t]|\x1b\[[0-9;]*[A-Za-z]|[\u200b\u200c\u200d\u2060\ufeff\u00ad])+"
)


def _indep_find_spans(
    text: str,
    *,
    extra_secrets: Iterable[str] = (),
    scrub_paths: Iterable[str] = (),
) -> list[tuple[int, int, str]]:
    """Independent secret extractor for verify_clean (never delegates to _collect_secret_spans)."""
    norm = _normalize(text)
    if not norm.text:
        return []
    found: list[tuple[int, int, str]] = [
        (*norm.raw_span(m.start(), m.end()), "pem") for m in _INDEP_PEM_RE.finditer(norm.text)
    ]
    found.extend(_scan_provider_patterns(text, norm, _INDEP_PROVIDER_PATTERNS))
    found.extend(_scan_contextual_anchors(norm, _INDEP_CONTEXT_ANCHORS))
    found.extend(_scan_extra_and_paths(text, norm, extra_secrets, scrub_paths))
    return found


def _has_orphaned_tail(cleaned_norm: _Normalized) -> bool:
    """Detect orphaned continuation tails after [REDACTED] without case, digit, or length exemptions."""
    nt = cleaned_norm.text
    n = len(nt)
    pos = 0
    while True:
        idx = nt.find(REDACTED, pos)
        if idx < 0:
            return False
        after = idx + len(REDACTED)
        pos = after
        if after >= n:
            continue
        ch = nt[after]
        # Immediately attached token char (e.g. from escaped break `[REDACTED]\\\ntail` or invisible control).
        if ch.isalnum() or ch in ("_", "-"):
            return True
        # Repeated horizontal whitespace / tab followed by non-structural continuation token.
        if ch == "\t" and _is_soft_break(nt, after):
            return True
        # Soft line break followed by a single bare continuation token (any case, length, or charset).
        if ch == "\n" and _is_soft_break(nt, after):
            nl = nt.find("\n", after + 1)
            next_line = nt[after + 1 :] if nl < 0 else nt[after + 1 : nl]
            if next_line and next_line != REDACTED and " " not in next_line and "\t" not in next_line:
                return True
    return False


def verify_clean(
    cleaned: str,
    *,
    raw_text: str | None = None,
    extra_secrets: Iterable[str] = (),
    scrub_paths: Iterable[str] = (),
) -> list[str]:
    """Independent fail-closed post-sanitization verifier.

    Returns a list of violation descriptions (empty iff verified clean).
    Runs independent patterns over the single offset-mapped normalized view, checks orphan tails
    after [REDACTED] without case/digit exemptions, and (when raw_text is provided) verifies no
    whole or split secret fragment from raw_text survived across any break or whitespace form.
    """
    if not isinstance(cleaned, str):
        return ["non-string cleaned output"]

    violations: list[str] = []
    cleaned_norm = _normalize(cleaned)
    cleaned_chunks = [chunk for chunk, _idxs in _iter_compacted_chunks(cleaned_norm)]

    # 1. Independent provider / PEM check on normalized view.
    if _INDEP_PEM_RE.search(cleaned_norm.text) or _scan_provider_patterns(cleaned, cleaned_norm, _INDEP_PROVIDER_PATTERNS):
        violations.append("independent_provider_shape")

    # 2. Independent contextual credential check on normalized view.
    if _scan_contextual_anchors(cleaned_norm, _INDEP_CONTEXT_ANCHORS):
        violations.append("independent_context_value")

    # 3. Orphaned tail after [REDACTED] (no case, digit, or length exemptions).
    if _has_orphaned_tail(cleaned_norm):
        violations.append("orphaned_wrapped_tail_after_redaction")

    # 4. Extra secrets & scrub paths on raw, normalized, and compacted views.
    for sec in extra_secrets:
        if isinstance(sec, str) and len(sec) >= 4:
            sec_compact = re.sub(r"[\n\t]+", "", _normalize(sec).text)
            if (
                sec in cleaned
                or (sec_compact and sec_compact in cleaned_norm.text)
                or (sec_compact and any(sec_compact in ch for ch in cleaned_chunks))
            ):
                violations.append("extra_secret_survived")
                break
    for p in scrub_paths:
        if isinstance(p, str) and len(p) >= 2:
            if p in cleaned or p in cleaned_norm.text:
                violations.append("local_path_survived")
                break

    # 5. Independent differential leak check against raw_text (no newline-specific splitting or case/digit exemptions).
    if isinstance(raw_text, str):
        raw_spans = _indep_find_spans(raw_text, extra_secrets=extra_secrets, scrub_paths=scrub_paths)
        for s, e, kind in raw_spans:
            secret_raw = raw_text[s:e]
            secret_norm = _normalize(secret_raw).text
            secret_compact = re.sub(r"[\n\t]+", "", secret_norm)
            if len(secret_compact) >= 4 and not _is_safe_context_value(secret_compact):
                if secret_compact in cleaned_norm.text or any(secret_compact in ch for ch in cleaned_chunks):
                    violations.append(f"raw_secret_survived:{kind}")
                    break

            pieces = [pc for pc in _FRAGMENT_SPLIT_RE.split(secret_raw) if pc]
            if len(pieces) > 1:
                for piece in pieces:
                    if _is_safe_context_value(piece):
                        continue
                    if len(piece) >= 4:
                        if piece in cleaned or piece in cleaned_norm.text:
                            violations.append(f"wrapped_secret_fragment_survived:{kind}")
                            break
                    elif len(piece) >= 2:
                        if re.search(rf"(?<![A-Za-z0-9]){re.escape(piece)}(?![A-Za-z0-9])", cleaned_norm.text):
                            violations.append(f"wrapped_secret_fragment_survived:{kind}")
                            break
            if violations:
                break

    return violations


def sanitize_text(
    text: str,
    *,
    extra_secrets: Iterable[str] = (),
    scrub_paths: Iterable[str] = (),
    replacement: str = REDACTED,
) -> tuple[str, int]:
    """Redact all secrets in text. Returns (sanitized_text, redacted_count)."""
    if not isinstance(text, str):
        raise SanitizationError(f"cannot sanitize non-string value of type {type(text).__name__}")
    raw_spans = _collect_secret_spans(text, extra_secrets=extra_secrets, scrub_paths=scrub_paths)
    merged = _merge_spans([(s, e) for s, e, _ in raw_spans])
    if not merged:
        return text, 0
    out: list[str] = []
    cursor = 0
    for start, end in merged:
        out.append(text[cursor:start])
        out.append(replacement)
        cursor = end
    out.append(text[cursor:])
    return "".join(out), len(merged)


def sanitize_value(
    value: Any,
    *,
    extra_secrets: Iterable[str] = (),
    scrub_paths: Iterable[str] = (),
) -> Any:
    """Recursively sanitize strings, dict keys & values, and lists."""
    if isinstance(value, str):
        cleaned, _ = sanitize_text(value, extra_secrets=extra_secrets, scrub_paths=scrub_paths)
        return cleaned
    if isinstance(value, list):
        return [sanitize_value(v, extra_secrets=extra_secrets, scrub_paths=scrub_paths) for v in value]
    if isinstance(value, tuple):
        return tuple(sanitize_value(v, extra_secrets=extra_secrets, scrub_paths=scrub_paths) for v in value)
    if isinstance(value, dict):
        return {
            sanitize_value(k, extra_secrets=extra_secrets, scrub_paths=scrub_paths): sanitize_value(
                v, extra_secrets=extra_secrets, scrub_paths=scrub_paths
            )
            for k, v in value.items()
        }
    return value


def keep_transcript(
    raw_text: str,
    dest_path: str,
    *,
    extra_secrets: Iterable[str] = (),
    scrub_paths: Iterable[str] = (),
    sanitizer: Callable[[str], tuple[str, int]] | None = None,
    sync: bool = True,
) -> dict[str, Any]:
    """Sanitize raw_text and persist it atomically to dest_path.

    Fail-closed: if sanitization raises, if the destination filename itself leaks a secret,
    if post-sanitization verification (both find_secrets and independent verify_clean) still
    detects any secret or wrapped tail, or if writing fails, NO transcript file is kept at
    dest_path and SanitizationError is raised.
    """
    global SYNC_COUNT
    extra_list = list(extra_secrets)
    scrub_list = list(scrub_paths)

    # Ensure destination filename itself doesn't embed a secret (e.g. secret inside an image/file name).
    dest_name = os.path.basename(dest_path)
    if find_secrets(dest_name, extra_secrets=extra_list, scrub_paths=scrub_list) or verify_clean(
        dest_name, extra_secrets=extra_list, scrub_paths=scrub_list
    ):
        if os.path.exists(dest_path):
            try:
                os.unlink(dest_path)
            except OSError:
                pass
        raise SanitizationError("destination transcript filename contains an unredacted secret")

    folder = os.path.dirname(os.path.abspath(dest_path))
    tmp = os.path.join(folder, f".{dest_name}.clean.{os.getpid()}.{uuid.uuid4().hex[:8]}")
    try:
        if not isinstance(raw_text, str):
            raise SanitizationError("transcript input must be str")
        if sanitizer is not None:
            cleaned, count = sanitizer(raw_text)
        else:
            cleaned, count = sanitize_text(raw_text, extra_secrets=extra_list, scrub_paths=scrub_list)

        if not isinstance(cleaned, str):
            raise SanitizationError("sanitizer did not return a string")

        # Post-sanitization fail-closed verification: run BOTH primary scanner AND independent verifier!
        leftover = find_secrets(cleaned, extra_secrets=extra_list, scrub_paths=scrub_list)
        if leftover:
            raise SanitizationError(
                f"post-sanitization verification failed: {len(leftover)} secret(s) still present ({leftover[0]['kind']})"
            )
        indep_issues = verify_clean(
            cleaned, raw_text=raw_text, extra_secrets=extra_list, scrub_paths=scrub_list
        )
        if indep_issues:
            raise SanitizationError(
                f"independent post-sanitization verification failed: {', '.join(indep_issues)}"
            )

        payload = cleaned.encode("utf-8")
        os.makedirs(folder, exist_ok=True)
        fd = os.open(tmp, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        try:
            _write_all(fd, payload)
            if sync:
                os.fsync(fd)
                SYNC_COUNT += 1
        finally:
            os.close(fd)
        os.replace(tmp, dest_path)
        return {"path": dest_path, "redactions": count, "bytes": len(payload)}
    except Exception as exc:
        # Fail-closed cleanup: remove temp file and ensure no unsanitized dest_path remains.
        for p in (tmp, dest_path):
            if os.path.lexists(p):
                try:
                    os.unlink(p)
                except OSError:
                    pass
        if isinstance(exc, SanitizationError):
            raise
        raise SanitizationError(f"transcript sanitization failed: {exc}") from exc
