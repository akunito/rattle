# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""How coverage is shown: ranges of lines, counts, shares and LCOV.

Owns: that text.
Never: running anything.
"""


def _line_ranges(lines):
    """"3, 7-9" for the missed ones of {line: ran}: a range has no line that ran in it."""
    out, last = [], None
    for line, ran in lines.items():
        if ran:
            last = None
        elif last is None:
            last = [line, line]
            out.append(last)
        else:
            last[1] = line
    return ", ".join("%d" % a if a == b else "%d-%d" % (a, b) for a, b in out)


def coverage_report(result):
    rows = [("File", "Lines", "Missed", "Run", "Missed lines")]
    total = missed = 0
    for file, lines in result.items():
        gone = sum(not ran for ran in lines.values())
        total, missed = total + len(lines), missed + gone
        rows.append((file, len(lines), gone, _share(len(lines), gone), _line_ranges(lines)))
    rows.append(("Total", total, missed, _share(total, missed), ""))
    width = max(len(row[0]) for row in rows)
    return "\n".join(("%-*s  %6s  %6s  %7s  %s" % ((width,) + row)).rstrip() for row in rows)


def counts_text(result, texts):
    """The source of each file with how often each of its lines ran; the others have no number."""
    out = []
    for file, lines in result.items():
        out.append(file)
        source = texts[file].split("\n")
        for number, line in enumerate(source[:-1] if source[-1] == "" else source, 1):
            out.append(("%10s  %5d  %s" % (lines.get(number, ""), number, line)).rstrip())
        out.append("")
    return "\n".join(out)


def _share(total, missed):
    """Rounded down, so that 100% means every line."""
    return "%.1f%%" % ((total - missed) * 1000 // total / 10) if total else "-"


def lcov_text(result, folder):
    """The report as lcov's "genhtml" and the coverage sites read it."""
    out = []
    for file, lines in result.items():
        out += ["TN:", "SF:%s" % (folder / file)]
        out += ["DA:%d,%d" % (line, ran) for line, ran in lines.items()]
        out += ["LF:%d" % len(lines), "LH:%d" % sum(ran > 0 for ran in lines.values()), "end_of_record"]
    return "".join(line + "\n" for line in out)
