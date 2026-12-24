# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""The one place that opens a URL.

Owns: which addresses and redirects are followed, and the limits of size.
Never: what the bytes mean.
"""

import urllib.error
import urllib.request

from . import index_records, safe_files


class _Redirects(urllib.request.HTTPRedirectHandler):
    max_redirections = 3

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if not newurl.startswith("https://"):
            raise index_records.Refusal("dl-scheme", "a redirect leaves https")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def fetch(url, most, missing_ok=False):
    """The bytes of an https:// URL, at most `most` of them, or None for a 404 when
    `missing_ok`. At most three redirects, all https. Nothing is sent but a fixed
    User-Agent."""
    if not url.startswith("https://"):
        raise index_records.Refusal("dl-scheme", "%s is not an https:// URL" % index_records.q(url))
    request = urllib.request.Request(url, headers={
        "User-Agent": "cargo-rattle/" + safe_files.VERSION, "Accept-Encoding": "identity"})
    try:
        with urllib.request.build_opener(_Redirects).open(request, timeout=60) as reply:
            data = reply.read(most + 1)
    except urllib.error.HTTPError as error:
        if error.code == 404 and missing_ok:
            return None
        raise index_records.Refusal("dl-status", "%s answered %d" % (index_records.q(url, 80), error.code)) from None
    except (urllib.error.URLError, OSError, ValueError) as error:
        raise index_records.Refusal("dl-unreachable", "%s could not be read: %s"
                                    % (index_records.q(url, 80), getattr(error, "reason", error))) from None
    if len(data) > most:
        raise index_records.Refusal("dl-too-big", "%s has more than %d bytes" % (index_records.q(url, 80), most))
    return data
