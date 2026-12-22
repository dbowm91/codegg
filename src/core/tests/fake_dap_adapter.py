import json
import sys
import time

seq = 1
mode = sys.argv[1] if len(sys.argv) > 1 else "normal"
breakpoint_requests = 0

if mode == "no-read":
    while True:
        time.sleep(60)

def read_packet():
    length = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        if line in (b"\r\n", b"\n"):
            break
        key, _, value = line.decode("ascii").partition(":")
        if key.lower() == "content-length":
            length = int(value.strip())
    if length is None or length > 4 * 1024 * 1024:
        return None
    return json.loads(sys.stdin.buffer.read(length))

def send(value):
    payload = json.dumps(value, separators=(",", ":")).encode()
    sys.stdout.buffer.write(f"Content-Length: {len(payload)}\r\n\r\n".encode() + payload)
    sys.stdout.buffer.flush()

def response(request, body=None, success=True, message=None):
    global seq
    send({"seq": seq, "type": "response", "request_seq": request["seq"], "command": request["command"], "success": success, "message": message, "body": body or {}})
    seq += 1

while True:
    request = read_packet()
    if request is None:
        break
    command = request.get("command")
    arguments = request.get("arguments", {})
    if command == "initialize":
        response(request, {"supportsConfigurationDoneRequest": True})
    elif command == "launch" or command == "attach":
        mode = arguments.get("env", {}).get("CODEGG_FAKE_DAP_MODE", mode)
        if mode == "exit-on-launch":
            break
        response(request, {})
    elif command == "setBreakpoints":
        breakpoint_requests += 1
        points = arguments.get("breakpoints", [])
        if mode == "hang-breakpoints":
            continue
        reject = (
            mode == "reject-breakpoints"
            or (mode == "reject-after-first-breakpoints" and breakpoint_requests > 1)
            or (mode == "reject-empty-breakpoints" and not points)
        )
        if reject:
            time.sleep(0.1)
            response(request, success=False, message="fake adapter rejected setBreakpoints")
        else:
            verified = mode != "unverified"
            response(request, {"breakpoints": [{"verified": verified, "message": None if verified else "not verified", "line": point["line"]} for point in points]})
    elif command == "configurationDone":
        response(request, {})
        send({"seq": seq, "type": "event", "event": "stopped", "body": {"reason": "breakpoint", "threadId": 1}})
        seq += 1
    elif command == "threads":
        if mode == "hang-threads":
            continue
        if mode == "oversize-threads":
            sys.stdout.buffer.write(b"Content-Length: 4194305\r\n\r\n")
            sys.stdout.buffer.flush()
            break
        response(request, {"threads": [{"id": 1, "name": "main"}]})
    elif command == "stackTrace":
        response(request, {"stackFrames": [{"id": 7, "name": "main", "source": {"path": arguments.get("source", "") or ""}, "line": 3, "column": 1}]})
    elif command == "scopes":
        count = 129 if mode == "many-results" else 1
        response(request, {"scopes": [{"name": f"scope-{index}", "variablesReference": 9, "expensive": False} for index in range(count)]})
    elif command == "variables":
        count = 513 if mode == "many-results" else 1
        response(request, {"variables": [{"name": f"v-{index}", "value": "42", "type": "int", "variablesReference": 0} for index in range(count)]})
    elif command == "evaluate":
        response(request, {"result": "42", "type": "int", "variablesReference": 0})
    elif command == "continue":
        response(request, {"allThreadsContinued": True})
        send({"seq": seq, "type": "event", "event": "terminated", "body": {}})
        seq += 1
        break
    elif command == "disconnect":
        if mode == "hang-disconnect":
            while True:
                time.sleep(60)
        response(request, {})
        break
    else:
        response(request, {})
