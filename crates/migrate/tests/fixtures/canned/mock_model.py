"""Stands in for an OpenAI-compatible chat completions endpoint in tests.
Turn 1 asks for one `run` tool call (the command in argv[2]); turn 2 stops.
Prints the port it listens on."""
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer

turns = []


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        ok = self.path.endswith("/chat/completions") and self.headers.get("Authorization") == "Bearer test-key"
        ok = ok and body["model"] == sys.argv[1] and body["tools"]
        if not ok:
            self.send_response(401)
            self.end_headers()
            return
        turns.append(body)
        if len(turns) == 1:
            call = {"id": "call_1", "type": "function",
                    "function": {"name": "run", "arguments": json.dumps({"command": sys.argv[2]})}}
            message = {"role": "assistant", "content": None, "tool_calls": [call]}
        else:
            tool = body["messages"][-1]
            assert tool["role"] == "tool" and tool["content"].startswith("exit code 0"), tool
            message = {"role": "assistant", "content": "The port is written."}
        reply = json.dumps({"choices": [{"message": message}], "usage": {"prompt_tokens": 10, "completion_tokens": 5}})
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(reply)))
        self.end_headers()
        self.wfile.write(reply.encode())


server = HTTPServer(("127.0.0.1", 0), Handler)
print(server.server_address[1], flush=True)
server.serve_forever()
