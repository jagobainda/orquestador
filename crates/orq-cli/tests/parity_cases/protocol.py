import json
import os
import sys
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path


def emit(value):
    print(json.dumps(value, ensure_ascii=False), flush=True)


def rpc():
    for line in sys.stdin.buffer:
        request = json.loads(line)
        method = request["method"]
        if "id" not in request:
            assert method == "initialized"
            continue
        if method == "initialize":
            result = {}
        elif os.environ.get("PARITY_QUOTA_DEADLINE"):
            continue
        elif method == "account/rateLimits/read":
            result = {"ordinaryUsageAllowed": False, "rateLimitResetCredits": True, "rateLimits": {
                "primary": {"usedPercent": 33, "resetsAt": 1262304000.125, "windowDurationMins": 300}}}
        elif method == "model/list":
            assert request["params"]["limit"] == 50
            result = {"data": [{"id": name, "displayName": name, "supportedReasoningEfforts": ["high"],
                                "isDefault": False} for name in ("gpt-6.1-sol", "gpt-6.2-sol")]}
        else:
            raise ValueError(method)
        emit({"id": request["id"], "result": result})


class KimiHandler(BaseHTTPRequestHandler):
    def do_GET(self):
        assert self.headers["Authorization"] == "Bearer parity-fixture"
        if self.path == "/api/v1/oauth/usage":
            data = {"kind": "ok", "quota": {"usages": {"limit5h": {"usedRatio": 0.125},
                                                       "p009_round_half_even": {"usedRatio": 0.0035}},
                                            "extraUsage": True}}
        elif self.path == "/api/v1/models":
            data = {"items": [{"model": "kimi-code/k3.1-pro", "display_name": "Kimi",
                               "support_efforts": ["high"], "default_effort": "high"}]}
        else:
            self.send_error(404)
            return
        body = json.dumps({"code": 0, "data": data}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def main(name, args):
    if marker := os.environ.get("PARITY_CALLBACK_MARKER"):
        time.sleep(0.8)
        Path(marker).write_bytes(b"done")
        return 0
    if args == ["--version"]:
        print(f"{name} 9.9.9 (falso)")
    elif name == "codex" and args == ["app-server"]:
        rpc()
    elif name == "kimi" and args[:3] == ["web", "--no-open", "--port"]:
        with HTTPServer(("127.0.0.1", int(args[3])), KimiHandler) as server:
            server.timeout = 4
            print("Token: parity-fixture", flush=True)
            server.handle_request()
    elif name == "agy" and args == ["-p", "/usage", "--output-format", "json"]:
        emit({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": [
            {"name": "Gemini Models", "buckets": [{"window": "5h", "remaining_fraction": 0.8125}]}]}}})
    elif name == "agy" and args == ["models"]:
        print("gemini-4-neon-high\tGemini (High)")
    elif name == "codex" and args[0] == "exec":
        brief = sys.stdin.buffer.read().decode()
        if "DORMIR" in brief:
            time.sleep(10)
        if "-o" in args:
            Path(args[args.index("-o") + 1]).write_bytes(brief.encode())
        emit({"type": "thread.started", "thread_id": "22222222-2222-4222-8222-222222222222"})
        emit({"type": "item.completed", "item": {"id": "item_0", "type": "agent_message", "text": brief}})
        return 7 if "FALLO" in brief else 0
    elif name == "kimi" and args[0] == "-p":
        assert sys.stdin.buffer.read() == b""
        assert os.environ["KIMI_DISABLE_CRON"] == "1"
        assert os.environ["KIMI_MODEL_THINKING_EFFORT"] == "high"
        emit({"type": "session.resume_hint", "session_id": "kimi-demo"})
        emit({"role": "assistant", "content": "Informe sintético"})
    elif name == "agy" and "--input-format" in args:
        brief = json.loads(sys.stdin.buffer.readline())
        emit({"event": "result", "result": {"status": "ERROR", "error": "quota exceeded",
                                            "response": brief["message"]["content"]}})
    elif name == "claude" and "--model" in args:
        sys.stdin.buffer.read()
        emit({"type": "system", "subtype": "init", "session_id": "22222222-2222-4222-8222-222222222222"})
    else:
        raise ValueError((name, args))
    return 0


sys.exit(main(sys.argv[1], sys.argv[2:]))

