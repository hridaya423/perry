"""A lab stand-in for the ChatGPT sign-in issuer and the hosts Codex calls after it, standard library only.

It serves HTTPS with a lab certificate. GET /oauth/authorize redirects to the request's
redirect_uri with a lab code, as the real page does after sign-in. POST /oauth/token answers the
code exchange and the API-key token exchange with lab tokens for EMAIL. Every other request gets
404. Every request is logged to --log as JSON lines, with form fields but never token values.
"""

from __future__ import annotations

import argparse
import base64
import json
import ssl
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlencode, urlsplit

EMAIL = "sam@perry-lab.test"
PLAN = "plus"
CODE = "lab-code"


def segment(value: dict) -> str:
    return base64.urlsafe_b64encode(json.dumps(value).encode()).decode().rstrip("=")


def lab_jwt(claims: dict) -> str:
    now = int(time.time())
    body = dict({"iss": "https://auth.openai.com", "aud": ["app_lab"], "iat": now, "exp": now + 30 * 86400}, **claims)
    return f"{segment({'alg': 'none', 'typ': 'JWT'})}.{segment(body)}.{segment({'lab': True})}"


def id_token() -> str:
    return lab_jwt({
        "email": EMAIL,
        "email_verified": True,
        "sub": "lab-user",
        "https://api.openai.com/profile": {"email": EMAIL, "email_verified": True},
        "https://api.openai.com/auth": {"chatgpt_plan_type": PLAN, "chatgpt_user_id": "lab-user",
                                        "user_id": "lab-user", "chatgpt_account_id": "lab-account",
                                        "organizations": []},
    })


def handler(write):
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *_):
            pass

        def reply(self, status: int, body: dict | None = None, headers: dict | None = None) -> None:
            data = json.dumps(body).encode() if body is not None else b""
            self.send_response(status)
            for name, value in (headers or {}).items():
                self.send_header(name, value)
            if body is not None:
                self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self):
            url = urlsplit(self.path)
            query = {key: values[0] for key, values in parse_qs(url.query).items()}
            host = self.headers.get("Host", "")
            write({"method": "GET", "host": host, "path": url.path,
                   "query": {key: (value if key not in ("code_challenge",) else len(value)) for key, value in query.items()}})
            if url.path == "/oauth/authorize" and query.get("redirect_uri"):
                target = query["redirect_uri"] + "?" + urlencode({"code": CODE, "state": query.get("state", "")})
                self.reply(302, None, {"Location": target})
            else:
                self.reply(404, {"error": "not in the lab"})

        def do_POST(self):
            url = urlsplit(self.path)
            raw = self.rfile.read(int(self.headers.get("Content-Length") or 0)).decode(errors="replace")
            form = {key: values[0] for key, values in parse_qs(raw).items()}
            if not form and raw.strip().startswith("{"):
                form = json.loads(raw)
            write({"method": "POST", "host": self.headers.get("Host", ""), "path": url.path,
                   "grant_type": form.get("grant_type"), "code": form.get("code"),
                   "client_id": form.get("client_id"), "redirect_uri": form.get("redirect_uri"),
                   "has_code_verifier": bool(form.get("code_verifier")),
                   "requested_token": form.get("requested_token"), "bearer": "Authorization" in self.headers})
            if url.path != "/oauth/token":
                self.reply(404, {"error": "not in the lab"})
            elif form.get("grant_type") == "authorization_code":
                if form.get("code") != CODE or not form.get("code_verifier"):
                    self.reply(400, {"error": "invalid_grant"})
                    return
                self.reply(200, {"id_token": id_token(), "access_token": lab_jwt({"scope": "lab"}),
                                 "refresh_token": "lab-refresh", "token_type": "Bearer", "expires_in": 30 * 86400})
            elif "token-exchange" in (form.get("grant_type") or ""):
                self.reply(200, {"access_token": "sk-lab-not-a-key", "token_type": "Bearer"})
            elif form.get("grant_type") == "refresh_token":
                self.reply(200, {"id_token": id_token(), "access_token": lab_jwt({"scope": "lab"}),
                                 "refresh_token": "lab-refresh"})
            else:
                self.reply(400, {"error": "unsupported_grant_type"})

    return Handler


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=443)
    parser.add_argument("--cert", required=True)
    parser.add_argument("--key", required=True)
    parser.add_argument("--log", required=True)
    arguments = parser.parse_args()
    lock = threading.Lock()

    def write(row: dict) -> None:
        with lock, open(arguments.log, "a", encoding="utf-8") as out:
            out.write(json.dumps(dict(row, t=round(time.time(), 3))) + "\n")

    server = ThreadingHTTPServer(("127.0.0.1", arguments.port), handler(write))
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(arguments.cert, arguments.key)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
