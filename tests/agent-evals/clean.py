"""Fail-closed transcript sanitizer for agent evals.

Redacts secrets of every known kind — including keys split across line breaks (\n / \r\n)
and keys embedded inside filenames / image names — BEFORE any transcript is kept on disk.
If sanitization fails or any secret remains after sanitization, NO transcript is kept.
"""
from __future__ import annotations

import os
import re
import uuid
from typing import Any, Callable, Iterable

REDACTED = "[REDACTED]"


class SanitizationError(Exception):
    """Raised when transcript sanitization fails; guarantees no output file is kept."""


# High-signal provider/token shapes. Lookbehind (?<![A-Za-z0-9]) matches after _, -, /, ., quotes,
# whitespace, etc. Unique multi-char prefixes also match directly inside filenames/image names.
_SHAPE_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("anthropic", re.compile(r"sk-ant-[A-Za-z0-9_-]{8,}")),
    ("openai_proj", re.compile(r"sk-proj-[A-Za-z0-9_-]{8,}")),
    ("openai", re.compile(r"(?<![A-Za-z0-9])sk-(?=[A-Za-z0-9_-]*[0-9A-Z])[A-Za-z0-9_-]{10,}")),
    ("github_pat", re.compile(r"github_pat_[A-Za-z0-9_]{20,}")),
    ("github", re.compile(r"gh[pousr]_[A-Za-z0-9_-]{8,}")),
    ("aws", re.compile(r"(?:AKIA|ASIA)[A-Z0-9]{12,}")),
    ("google", re.compile(r"AIza[A-Za-z0-9_-]{8,}")),
    ("slack", re.compile(r"xox[abprs]-[A-Za-z0-9_-]{8,}")),
    ("stripe", re.compile(r"[rs]k_(?:live|test)_[A-Za-z0-9]{8,}")),
    ("gitlab", re.compile(r"glpat-[A-Za-z0-9_-]{16,}")),
    ("huggingface", re.compile(r"(?<![A-Za-z0-9])hf_[A-Za-z0-9]{16,}")),
    ("npm", re.compile(r"(?<![A-Za-z0-9])npm_[A-Za-z0-9]{16,}")),
    ("pypi", re.compile(r"pypi-[A-Za-z0-9_-]{16,}")),
    ("jwt", re.compile(r"eyJ[A-Za-z0-9_-]{6,}(?:\.[A-Za-z0-9_-]{4,})+")),
)

# Multi-line private key PEM blocks (complete or truncated after BEGIN mark).
_PEM_COMPLETE_RE = re.compile(
    r"-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY(?: BLOCK)?-----"
)
_PEM_TRUNCATED_RE = re.compile(
    r"-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----(?:\r?\n(?:[A-Za-z0-9+/=]{16,}|(?:Proc-Type|DEK-Info): [^\r\n]+))+"
)

# Contextual patterns where the matched secret is in group(1).
_SECRET_NAME = (
    r"(?:deckhand_(?:control_|claude_|mod_)?token"
    r"|passw(?:or)?d|passphrase|secret|token"
    r"|(?:api|access|private|secret|stripe|master|encryption|signing)[_-]?key"
    r"|credentials?|auth(?:orization)?)"
)

_CONTEXT_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    # Authorization / X-Api-Key / X-Auth-Token headers
    ("auth_header", re.compile(r"(?i)\b(?:authorization|x-[a-z0-9-]*(?:key|token|secret|auth[a-z-]*))\s*:\s*(?:(?:bearer|basic|token)\s+)?([^\s\"'`,;}{)\]]{6,})")),
    # Cookie header values
    ("cookie", re.compile(r"(?i)\bcookie\s*:\s*([^\r\n]{6,})")),
    # URL user:pass@host
    ("url_creds", re.compile(r"(?i)[a-z][a-z0-9+.-]*://[^\s/:?#\"'`<>\\,;&]+:([^\s/?#\"'`<>\\,;&]{3,128})@")),
    # URL query secret params (?token=... / &api_key=...)
    ("url_query", re.compile(r"(?i)[?&](?:[a-z0-9_.-]*(?:token|key|secret|password|auth)[a-z0-9_.-]*)=([^&#\s\"'<>]{4,})")),
    # JSON / YAML / env / shell assignments: API_KEY=val, "token": "val"
    ("kv_quoted", re.compile(rf"(?i)\b{_SECRET_NAME}[\"']?\s*[:=]\s*[\"']([^\"'\r\n]{{4,}})[\"']")),
    ("kv_bare", re.compile(rf"(?i)\b{_SECRET_NAME}\s*[:=]\s*([^\s\"'`,;}}{{\)\]]{{4,}})")),
    # CLI flags: --token VAL, --api-key=VAL, curl -u user:pass
    ("cli_flag", re.compile(rf"(?i)--(?:[a-z0-9]+[-_])*{_SECRET_NAME}(?:=|\s+)([^\s\"'`]{{4,}})")),
    ("curl_user", re.compile(r"(?i)\b(?:curl|wget)\b[^\r\n;|&]*?(?:-u|--user)(?:=|\s+)[\"']?([A-Za-z0-9_.-]+:[^\s\"']{3,})[\"']?")),
    # Standalone Bearer / Basic token
    ("bearer", re.compile(r"(?i)\b(?:bearer|basic)\s+([A-Za-z0-9._~+/=-]{8,})")),
)

_IMAGE_EXT_TAIL_RE = re.compile(r"\.(?:png|jpe?g|webp|gif|bmp|tiff?|svg|ico|heic|pdf)$", re.IGNORECASE)
_PLAIN_WORD_RE = re.compile(r"^[a-z_]{1,10}$")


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


def _build_unwrapped(text: str) -> tuple[str, list[int]]:
    """Strip line breaks (\r\n, \n, and backslash line continuations) while mapping each char back to text."""
    chars: list[str] = []
    orig_idx: list[int] = []
    i = 0
    n = len(text)
    while i < n:
        if text[i] == "\\" and i + 1 < n and text[i + 1] in ("\r", "\n"):
            i += 1
            if i + 1 < n and text[i] == "\r" and text[i + 1] == "\n":
                i += 2
            else:
                i += 1
            continue
        if text[i] == "\r" and i + 1 < n and text[i + 1] == "\n":
            i += 2
            continue
        if text[i] == "\n":
            i += 1
            continue
        chars.append(text[i])
        orig_idx.append(i)
        i += 1
    return "".join(chars), orig_idx


def _trim_wrapped_span(text: str, start: int, end: int, pattern: re.Pattern[str]) -> tuple[int, int]:
    """Keep all wrapped key lines, but avoid swallowing an unrelated plain lowercase word on a later line."""
    raw = text[start:end]
    if "\n" not in raw:
        trim = _strip_image_ext(raw)
        return start, start + trim

    # Split into line segments preserving exact offsets in `text`.
    parts: list[tuple[int, int, str]] = []
    pos = start
    for seg in re.split(r"(\r?\n)", raw):
        seg_end = pos + len(seg)
        parts.append((pos, seg_end, seg))
        pos = seg_end

    # Walk backwards dropping trailing newline + plain lowercase word when prefix already matches pattern.
    last_idx = len(parts) - 1
    while last_idx >= 2:
        seg_s, seg_e, seg_txt = parts[last_idx]
        if seg_txt in ("\n", "\r\n"):
            last_idx -= 1
            continue
        # Check if what remains on the full line in `text` starts with a plain lowercase word followed by space or EOF.
        after_end = text[seg_e : seg_e + 1]
        is_plain = bool(_PLAIN_WORD_RE.match(seg_txt)) and (after_end in ("", " ", "\t", "\r", "\n"))
        if is_plain:
            prefix_end = parts[last_idx - 2][1]
            prefix_unwrapped, _ = _build_unwrapped(text[start:prefix_end])
            if pattern.fullmatch(prefix_unwrapped):
                last_idx -= 2
                continue
        break

    final_end = parts[last_idx][1]
    trim = _strip_image_ext(text[start:final_end])
    return start, start + trim


def _collect_secret_spans(
    text: str,
    *,
    extra_secrets: Iterable[str] = (),
    scrub_paths: Iterable[str] = (),
) -> list[tuple[int, int, str]]:
    """Find all (start, end, kind) spans of secrets in text (including newline-split keys)."""
    found: list[tuple[int, int, str]] = []

    # 1. PEM private keys (complete & truncated)
    for pat in (_PEM_COMPLETE_RE, _PEM_TRUNCATED_RE):
        for m in pat.finditer(text):
            found.append((m.start(), m.end(), "private_key"))

    # 2. Direct single-line shape matches
    for kind, pat in _SHAPE_PATTERNS:
        for m in pat.finditer(text):
            trim = _strip_image_ext(m.group(0))
            if trim > 0:
                found.append((m.start(), m.start() + trim, kind))

    # 3. Contextual patterns (headers, URLs, env/JSON/CLI flags)
    for kind, pat in _CONTEXT_PATTERNS:
        for m in pat.finditer(text):
            val = m.group(1)
            if val == REDACTED or text[m.start(1) : m.start(1) + len(REDACTED)] == REDACTED:
                continue
            found.append((m.start(1), m.end(1), kind))

    # 4. Line-unwrapped pass: catches keys split across \n or \r\n (or \\\n continuations)
    unwrapped, orig_idx = _build_unwrapped(text)
    if unwrapped:
        for kind, pat in _SHAPE_PATTERNS:
            for m in pat.finditer(unwrapped):
                u_s, u_e = m.start(), m.end()
                orig_s = orig_idx[u_s]
                orig_e = orig_idx[u_e - 1] + 1
                if "\n" in text[orig_s:orig_e]:
                    orig_s, orig_e = _trim_wrapped_span(text, orig_s, orig_e, pat)
                else:
                    trim = _strip_image_ext(text[orig_s:orig_e])
                    orig_e = orig_s + trim
                if orig_e > orig_s:
                    found.append((orig_s, orig_e, f"{kind}_split"))

    # 5. Caller-registered synthetic/known secrets (exact and split across line breaks)
    for sec in extra_secrets:
        if not isinstance(sec, str) or len(sec) < 4:
            continue
        sec_pat = re.compile(re.escape(sec))
        for m in sec_pat.finditer(text):
            found.append((m.start(), m.end(), "extra_secret"))
        if unwrapped:
            for m in sec_pat.finditer(unwrapped):
                orig_s = orig_idx[m.start()]
                orig_e = orig_idx[m.end() - 1] + 1
                found.append((orig_s, orig_e, "extra_secret_split"))

    # 6. Optional local path scrubbing (e.g. REAL_HOME)
    for p in scrub_paths:
        if not isinstance(p, str) or len(p) < 2:
            continue
        for m in re.finditer(re.escape(p), text):
            found.append((m.start(), m.end(), "local_path"))

    return found


def find_secrets(
    text: str,
    *,
    extra_secrets: Iterable[str] = (),
    scrub_paths: Iterable[str] = (),
) -> list[dict[str, Any]]:
    """Return every detected secret span in text (used for post-sanitization verification)."""
    if not isinstance(text, str):
        raise SanitizationError("input to find_secrets must be str")
    spans = _collect_secret_spans(text, extra_secrets=extra_secrets, scrub_paths=scrub_paths)
    return [{"start": s, "end": e, "kind": k} for s, e, k in spans]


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
) -> dict[str, Any]:
    """Sanitize raw_text and persist it atomically to dest_path.

    Fail-closed: if sanitization raises, if the destination filename itself leaks a secret,
    if post-sanitization verification still detects any secret, or if writing fails,
    NO transcript file is kept at dest_path and SanitizationError is raised.
    """
    extra_list = list(extra_secrets)
    scrub_list = list(scrub_paths)

    # Ensure destination filename itself doesn't embed a secret (e.g. secret inside an image/file name).
    dest_name = os.path.basename(dest_path)
    if find_secrets(dest_name, extra_secrets=extra_list, scrub_paths=scrub_list):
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

        # Post-sanitization fail-closed verification: refuse to keep if ANY secret survives!
        leftover = find_secrets(cleaned, extra_secrets=extra_list, scrub_paths=scrub_list)
        if leftover:
            raise SanitizationError(
                f"post-sanitization verification failed: {len(leftover)} secret(s) still present ({leftover[0]['kind']})"
            )

        os.makedirs(folder, exist_ok=True)
        fd = os.open(tmp, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        try:
            os.write(fd, cleaned.encode("utf-8"))
        finally:
            os.close(fd)
        os.replace(tmp, dest_path)
        return {"path": dest_path, "redactions": count, "bytes": len(cleaned.encode("utf-8"))}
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
