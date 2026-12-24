# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""What the times of a benchmark say: the estimate, its interval, the noise and the change.

Owns: the arithmetic and its words.
Never: a clock, a file, or a program; everything here is a function of its arguments.
"""

import math
import random

_BENCH_RESAMPLES = 2000  # bootstrap resamples: criterion takes 100,000, and a run here is slow
_BENCH_CONFIDENCE = 0.95
_BENCH_SIGNIFICANCE = 0.05  # criterion's significance level
_BENCH_NOISE = 0.02  # the least noise that is assumed (criterion's guide: +-2%)
_BENCH_BLOCKS = 5  # the parts of a run, in time order, whose means show its noise
_BENCH_T = 2.776  # Student's t, two-sided 95%, for _BENCH_BLOCKS - 1 degrees of freedom


def _mean(values):
    return sum(values) / len(values)


def _percentile(ordered, fraction):
    """The value at `fraction` (0 to 1) of an ascending list, by linear interpolation."""
    place = (len(ordered) - 1) * fraction
    low = int(place)
    high = min(low + 1, len(ordered) - 1)
    return ordered[low] + (ordered[high] - ordered[low]) * (place - low)


def _draw(values, count, rng):
    return [values[rng.randrange(len(values))] for _ in range(count)]


def _resample(values, rng):
    return _draw(values, len(values), rng)


def _interval(draws, level):
    ordered = sorted(draws)
    return _percentile(ordered, (1 - level) / 2), _percentile(ordered, 1 - (1 - level) / 2)


def bench_estimate(samples, seed=1):
    """(low, mean, high) in the samples' unit: the mean of the samples, and the bounds of its
    95% confidence interval by the bootstrap (criterion prints `time: [low best high]`, and takes
    the slope of a line through its samples for `best`; one run is one sample here, so the mean)."""
    rng = random.Random(seed)
    mean = _mean(samples)
    low, high = _interval([_mean(_resample(samples, rng)) for _ in range(_BENCH_RESAMPLES)],
                          _BENCH_CONFIDENCE)
    return min(low, mean), mean, max(high, mean)


def bench_outliers(samples):
    """{"low severe", "low mild", "high mild", "high severe": count}, by Tukey's fences at
    1.5 and 3 times the interquartile range (criterion's "Analysis Process"). Outliers stay in the
    data; they are only counted."""
    ordered = sorted(samples)
    q1, q3 = _percentile(ordered, 0.25), _percentile(ordered, 0.75)
    iqr = q3 - q1
    counts = {"low severe": 0, "low mild": 0, "high mild": 0, "high severe": 0}
    for x in ordered:
        if x < q1 - 3 * iqr:
            counts["low severe"] += 1
        elif x < q1 - 1.5 * iqr:
            counts["low mild"] += 1
        elif x > q3 + 3 * iqr:
            counts["high severe"] += 1
        elif x > q3 + 1.5 * iqr:
            counts["high mild"] += 1
    return counts


def _t(new, old):
    """Welch's t of two lists of times; infinite when they differ and have no spread."""
    gap = _mean(new) - _mean(old)
    spread = 0.0
    for part in (new, old):
        if len(part) > 1:
            m = _mean(part)
            spread += sum((x - m) ** 2 for x in part) / (len(part) - 1) / len(part)
    if spread == 0:
        return 0.0 if gap == 0 else math.copysign(math.inf, gap)
    return gap / math.sqrt(spread)


def bench_change(new, old, seed=1):
    """(low, change, high, p) for new samples against saved ones: the relative change of the
    mean (-0.1 is 10% faster) with its 95% bootstrap interval, and the p that a difference
    this large comes from chance (criterion: a bootstrapped t-test, from the pooled samples)."""
    rng = random.Random(seed)
    change = _mean(new) / _mean(old) - 1
    low, high = _interval([_mean(_resample(new, rng)) / _mean(_resample(old, rng)) - 1
                           for _ in range(_BENCH_RESAMPLES)], _BENCH_CONFIDENCE)
    pool = new + old
    seen = abs(_t(new, old))
    as_large = sum(1 for _ in range(_BENCH_RESAMPLES)
                   if abs(_t(_draw(pool, len(new), rng), _draw(pool, len(old), rng))) >= seen)
    return min(low, change), change, max(high, change), as_large / _BENCH_RESAMPLES


def bench_noise(new, old=None):
    """How far apart (0.03 is 3%) the means of two runs of ONE program can be by chance, 95 times
    in 100, as measured in these samples; without `old`, for a second run like `new`.

    The bootstrap takes the samples as independent. Runs that follow each other are not: the
    machine gets warm or busy for a while, and all of them are slower. So the samples are cut, in
    the order they were taken, into _BENCH_BLOCKS parts, and the spread of the parts' means is
    used ("batch means"). It cannot see what changes only between one command and the next."""
    def variance_of_mean(samples):
        count = min(_BENCH_BLOCKS, len(samples))
        ends = [len(samples) * i // count for i in range(count + 1)]
        means = [_mean(samples[a:b]) for a, b in zip(ends, ends[1:])]
        middle = _mean(means)
        return sum((x - middle) ** 2 for x in means) / (count - 1) / count

    old = new if old is None else old
    return _BENCH_T * math.sqrt(variance_of_mean(new) + variance_of_mean(old)) / _mean(old)


def bench_verdict(low, high, p, noise=_BENCH_NOISE):
    """The sentence criterion prints under a change line, with `noise` as its threshold."""
    if p >= _BENCH_SIGNIFICANCE:
        return "No change in performance detected."
    if low > noise and high > noise:
        return "Performance has regressed."
    if low < -noise and high < -noise:
        return "Performance has improved."
    return "Change within noise threshold."


def format_time(nanoseconds, micro="\u00b5"):
    """`12.345 ms`: the unit that keeps the number from 1 to 1000, five digits (as criterion)."""
    for unit, size in (("s", 1e9), ("ms", 1e6), (micro + "s", 1e3), ("ns", 1.0)):
        if nanoseconds >= size or unit == "ns":
            value = nanoseconds / size
            decimals = 4 if value < 10 else 3 if value < 100 else 2 if value < 1000 else 1
            return "%.*f %s" % (decimals, value, unit)


def format_percent(fraction):
    return "%+.3f%%" % (fraction * 100)


def bench_report(name, samples, saved, micro="\u00b5", same_program=False, seen=()):
    """The lines for one benchmark, as criterion prints them: the time, the change against `saved`
    (a list of times, or None), and the outliers; and between them the noise, which criterion does
    not print. `same_program` says that `saved` are times of this very program; `seen` are the
    differences that earlier pairs of runs of one program had."""
    low, mean, high = bench_estimate(samples)
    lines = [] if len(name) < 24 else [name]  # a long name has a line of its own
    lines.append("%stime:   [%s %s %s]" % (
        name.ljust(24) if len(name) < 24 else " " * 24,
        format_time(low, micro), format_time(mean, micro), format_time(high, micro)))
    measured = bench_noise(samples, saved)
    noise = max([_BENCH_NOISE, measured, *seen])
    lines.append("%snoise:  %.2f%% (this run%s: %.2f%%%s; at least %.0f%%)" % (
        " " * 24, noise * 100, " and the last" if saved else "", measured * 100,
        "; the same program before: %.2f%%" % (max(seen) * 100) if seen else "",
        _BENCH_NOISE * 100))
    if saved:
        lo, ch, hi, p = bench_change(samples, saved)
        lines.append("%schange: [%s %s %s] (p = %.2f %s %.2f)" % (
            " " * 24, format_percent(lo), format_percent(ch), format_percent(hi), p,
            "<" if p < _BENCH_SIGNIFICANCE else ">", _BENCH_SIGNIFICANCE))
        lines.append(" " * 24 + (
            "The program is the same as in the last run: this difference is noise."
            if same_program else bench_verdict(lo, hi, p, noise)))
    counts = bench_outliers(samples)
    total = sum(counts.values())
    if total:
        lines.append("Found %d outlier%s among %d measurements (%.2f%%)" % (
            total, "" if total == 1 else "s", len(samples), 100 * total / len(samples)))
        lines += ["  %d (%.2f%%) %s" % (n, 100 * n / len(samples), kind)
                  for kind, n in counts.items() if n]
    return lines
