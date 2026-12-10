#!/usr/bin/env python3
"""Revokes the Apple Development certificates CI made through the API key.

mobile-release.yml archives with automatic signing. A fresh runner has no
development certificate, so Xcode makes one through the App Store Connect API
key on every run, and its private key is gone when the runner ends. Left alone
they pile up until the team reaches Apple's limit and the archive fails with
"Your account has reached the maximum number of certificates". So the workflow
runs this before the archive and again after the upload:

    ASC_KEY_ID=... ASC_ISSUER_ID=... ASC_KEY_PATH=AuthKey.p8 \\
      python3 -I mobile/store/revoke-ci-certificates.py

A certificate made through an API key is named "Created via API" in App Store
Connect; one a person made in Xcode carries their name and is left alone, as
are distribution and Developer ID certificates. Only the standard library and
`openssl` touch the key, so no third-party package sees it. `--dry-run` lists
what it would revoke.
"""

import argparse
import base64
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

API = "https://api.appstoreconnect.apple.com/v1"
# DEVELOPMENT is "Apple Development"; IOS_DEVELOPMENT the older "iOS Development".
TYPES = ("DEVELOPMENT", "IOS_DEVELOPMENT")
MARK = "Created via API"


class HttpsSameHost(urllib.request.HTTPRedirectHandler):
    # urllib keeps the Authorization header across a redirect, so follow one
    # only over https to the same host: the token must not leave it.
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        old, new = urllib.parse.urlsplit(req.full_url), urllib.parse.urlsplit(newurl)
        if new.scheme.lower() != "https" or new.hostname != old.hostname:
            sys.exit(f"{req.get_method()} {old.path}: refused a redirect to {new.scheme}://{new.hostname}")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


OPENER = urllib.request.build_opener(HttpsSameHost)


def b64url(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def der_to_raw(der, size=32):
    """openssl writes an ECDSA signature as DER; a JWT wants r and s side by side."""
    if der[0] != 0x30:
        raise ValueError("not a DER sequence")
    i = 3 if der[1] & 0x80 else 2  # a P-256 signature is never long enough for more
    out = b""
    for _ in range(2):
        if der[i] != 0x02:
            raise ValueError("not a DER integer")
        n = der[i + 1]
        value = der[i + 2:i + 2 + n].lstrip(b"\0")
        if len(value) > size:
            raise ValueError("integer too long")
        out += value.rjust(size, b"\0")
        i += 2 + n
    return out


def token(key_id, issuer, key_path):
    """A JWT for the App Store Connect API, valid for the 20 minutes it allows."""
    now = int(time.time())
    header = b64url(json.dumps({"alg": "ES256", "kid": key_id, "typ": "JWT"}).encode())
    claims = b64url(json.dumps({
        "iss": issuer,
        "iat": now,
        "exp": now + 1200,
        "aud": "appstoreconnect-v1",
    }).encode())
    signing_input = f"{header}.{claims}".encode()
    der = subprocess.run(["openssl", "dgst", "-sha256", "-sign", key_path],
                         input=signing_input, capture_output=True, check=True).stdout
    return f"{signing_input.decode()}.{b64url(der_to_raw(der))}"


def call(method, url, auth):
    if urllib.parse.urlsplit(url).scheme.lower() != "https":
        sys.exit(f"{method} {url.split('?')[0]}: only https URLs are allowed")
    req = urllib.request.Request(url, method=method)
    req.add_header("Authorization", "Bearer " + auth)
    try:
        with OPENER.open(req, timeout=60) as res:
            text = res.read()
    except urllib.error.HTTPError as e:
        # Apple's error body says what is wrong; it holds no secret.
        sys.exit(f"{method} {url.split('?')[0]}: {e.code} {e.read().decode(errors='replace')}")
    return json.loads(text) if text else {}


def made_by_ci(cert):
    a = cert.get("attributes", {})
    return a.get("certificateType") in TYPES and (
        MARK in (a.get("name") or "") or MARK in (a.get("displayName") or ""))


def certificates(auth):
    query = urllib.parse.urlencode({
        "filter[certificateType]": ",".join(TYPES),
        "fields[certificates]": "name,displayName,certificateType,serialNumber,expirationDate",
        "limit": 200,
    })
    url = f"{API}/certificates?{query}"
    while url:
        page = call("GET", url, auth)
        yield from page.get("data", [])
        url = page.get("links", {}).get("next")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--dry-run", action="store_true", help="list them, revoke nothing")
    args = ap.parse_args()

    env = {k: os.environ.get(k) for k in ("ASC_KEY_ID", "ASC_ISSUER_ID", "ASC_KEY_PATH")}
    missing = [k for k, v in env.items() if not v]
    if missing:
        sys.exit(f"{', '.join(missing)} not set")
    auth = token(env["ASC_KEY_ID"], env["ASC_ISSUER_ID"], env["ASC_KEY_PATH"])

    found = [c for c in certificates(auth) if made_by_ci(c)]
    for cert in found:
        a = cert["attributes"]
        what = f"{a.get('name')} ({a.get('serialNumber')}, expires {a.get('expirationDate')})"
        if args.dry_run:
            print(f"Would revoke {what}")
        else:
            call("DELETE", f"{API}/certificates/{cert['id']}", auth)
            print(f"Revoked {what}")
    if not found:
        print("No development certificates made through the API.")


if __name__ == "__main__":
    main()
