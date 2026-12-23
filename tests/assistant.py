"""Run through mise on macOS. Only synthetic content and a temporary loopback server are used."""

import base64
import json
import struct
import subprocess
import threading
import uuid
from http.server import BaseHTTPRequestHandler, HTTPServer


class ChatHandler(BaseHTTPRequestHandler):
    def do_GET(self):
        assert self.headers.get("Authorization") == "Bearer fake-list-only"
        self.server.gets.append(self.path)
        if "/denied/" in self.path:
            self.send_error(401)
            return
        if "/redirect/" in self.path:
            self.send_response(302)
            self.send_header("Location", "/unexpected")
            self.end_headers()
            return
        self.send_response(200)
        self.end_headers()
        key = "after_id" if self.headers.get("anthropic-version") else "after"
        if "?" in self.path:
            assert self.path.endswith(f"models?{key}=model-a")
            body = {"data": [{"id":"model-a"}, {"id":"model-b"}, None, {"id":"bad\nvalue"}]}
        else:
            body = {"data":[{"id":"model-a"}], "last_id":"model-a", "has_more":True}
        self.wfile.write(json.dumps(body).encode())

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.requests.append((self.path, self.headers.get("Authorization"), body))
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        if self.path.endswith("/messages"):
            limit = body["messages"][0]["content"] == "limit"
            blocks = [{"type": "thinking", "thinking": "ignored-block"}]
            if body["system"].startswith("翻译\n"):
                translated = [{"box":[20,20,800,220],"text":"第一段"},{"box":[20,405,800,220],"text":"第二段"}]
                blocks.append({"type":"text","text":json.dumps({"blocks":translated})})
            elif not limit:
                blocks.extend([{"type": "text", "text": "first"}, {"type": "text", "text": "second"}])
            reply = {"content": blocks, "stop_reason": "max_tokens" if limit else "end_turn"}
            reply["usage"] = {
                "input_tokens": 12, "cache_read_input_tokens": 30, "cache_creation_input_tokens": 8,
                "output_tokens": 100, "thinking_tokens": 80,
            }
        else:
            reply = {"choices": [{"message": {"content": "model reply"}}]}
            if "max_tokens" in body:
                reply["usage"] = {
                    "prompt_tokens": 110, "completion_tokens": 50, "total_tokens": 160,
                    "prompt_tokens_details": {"cached_tokens": 90},
                    "completion_tokens_details": {"reasoning_tokens": 35},
                }
        self.wfile.write(json.dumps(reply).encode())


def test_assistant():
    path = f"/{uuid.uuid4()}/v1"
    with HTTPServer(("127.0.0.1", 0), ChatHandler) as server:
        server.requests = []
        server.gets = []
        endpoint = f"http://127.0.0.1:{server.server_port}{path}"
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            subprocess.run(["sh", "tests/native.sh", endpoint], check=True, timeout=90)
        finally:
            server.shutdown()
    assert server.gets == [path + suffix for suffix in [
        "/models", "/models?after=model-a", "/models", "/models?after_id=model-a",
        "/denied/models", "/redirect/models"]]
    expected = [
        ("翻译", "测试文本"), ("文本提取", "测试文本"), ("总结", "测试文本"),
        ("识别\n保留换行", (120, 60)), ("图片提取", (240, 100)),
        ("翻译", (240, 100)), ("总结", (240, 100)),
    ]
    for (route, auth, body), (prompt, value) in zip(server.requests[:7], expected, strict=True):
        assert route == path + "/chat/completions"
        assert auth == (None if isinstance(value, str) else "Bearer synthetic-test-key")
        assert set(body) == {"model", "messages"}
        system, user = body["messages"]
        assert system == {"role": "system", "content": prompt}
        assert user["role"] == "user"
        content = user["content"]
        if isinstance(value, str):
            assert body["model"] == "text-model" and isinstance(content, str) and value in content
        else:
            assert body["model"] == "vision-model"
            text, image = content
            assert text["type"] == "text" and image["type"] == "image_url"
            header, payload = image["image_url"]["url"].split(",", 1)
            assert header == "data:image/png;base64"
            pixels = base64.b64decode(payload, validate=True)
            assert pixels.startswith(b"\x89PNG\r\n\x1a\n")
            assert struct.unpack(">II", pixels[16:24]) == value
    assert len(server.requests) == 15 and all(auth is None for _, auth, _ in server.requests[7:])
    chat, text, image, adaptive, defaults, translation, summary, limit = server.requests[7:]
    assert chat[2]["reasoning_effort"] == "low" and chat[2]["max_tokens"] == 4096
    assert chat[2]["temperature"] == 0 and chat[2]["top_p"] == 0.8
    assert text[0] == path + "/messages"
    assert text[2] == {
        "model": "MiniMax-M3", "system": "翻译", "thinking": {"type": "disabled"},
        "max_tokens": 4096, "messages": [{"role": "user", "content": "text settings"}],
    }
    assert image[0] == path.removesuffix("/v1") + "/anthropic/v1/messages"
    body = image[2]
    assert body["system"] == "图片提取" and body["model"] == "MiniMax-M4"
    assert body["thinking"] == {"type": "adaptive"} and body["output_config"] == {"effort": "high"}
    assert body["max_tokens"] == 8192 and "temperature" not in body and "top_p" not in body
    part = body["messages"][0]["content"][1]
    assert part["type"] == "image" and part["source"]["type"] == "base64"
    assert part["source"]["media_type"] == "image/png"
    assert struct.unpack(">II", base64.b64decode(part["source"]["data"])[16:24]) == (240, 100)
    assert adaptive[2]["thinking"] == {"type": "adaptive"} and "output_config" not in adaptive[2]
    assert set(defaults[2]) == {"system", "messages", "model"}
    for (route, _, body), prompt in [(translation, "翻译"), (summary, "总结")]:
        assert route == image[0] and body["system"].splitlines()[0] == prompt and body["model"] == "MiniMax-M4"
        assert ("blocks" in body["system"]) == (prompt == "翻译")
        assert body["output_config"] == {"effort": "high"} and body["max_tokens"] == 8192
        source = body["messages"][0]["content"][1]["source"]
        assert struct.unpack(">II", base64.b64decode(source["data"])[16:24]) == (340, 150)
    assert limit[2]["messages"][0]["content"] == "limit"
    print("Verified 6 model list requests, 15 generations, inline translation, model routing and parameters.")


if __name__ == "__main__":
    test_assistant()
