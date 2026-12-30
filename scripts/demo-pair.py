"""Two independent local example clients. Neither reads the server's private profile."""
import argparse
import http.client
import json
from pathlib import Path
import subprocess
import sys
import time


def actor(name, port, at):
    key = (Path(".myworld/keys/world-demo") / f"actor-{name}.key").read_text("ascii")
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)

    def call(method, resource, data=None):
        headers = {"Authorization": f"Bearer {key}", "Content-Type": "application/json"}
        body = json.dumps(data) if data is not None else None
        conn.request(method, f"/v1/{resource}", body, headers)
        response = conn.getresponse()
        result = json.loads(response.read())
        if response.status != 200:
            raise RuntimeError(f"{name} {resource} HTTP {response.status} {result['error']}")
        return result

    try:
        charter = call("GET", "charter")
        if charter["world"] != "demo" or charter["actor"] != name:
            raise RuntimeError("unexpected demo identity")
        before = call("POST", "observe")
        inbox = call("GET", "inbox")
        if at is None:
            at = inbox["tick"] + 5
        request_id = inbox["last_id"] + 1
        action = {"kind": "operate", "code": 42, **before["position"]}
        call("POST", "actions", {"id": request_id, "at": at, "action": action})
        if name == "alpha":
            say = {"kind": "say", "text": "Both sides, same tick."}
            call("POST", "actions", {"id": request_id + 1, "at": at, "action": say})
            print(at)
            return

        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            inbox = call("GET", "inbox")
            if inbox["tick"] >= at:
                break
            time.sleep(0.05)
        else:
            raise TimeoutError("world did not reach the scheduled tick")
        after = call("POST", "observe")
        messages = [m for m in inbox["messages"] if m["tick"] == at and m["from"] == "alpha"]

        def center(observation):
            return next((c["state"] for c in observation["cells"] if (c["x"], c["y"]) == (3, 1)), None)

        print(f"beta observed tick {after['tick']}, center {center(before)} -> {center(after)}")
        for message in messages:
            print(f"alpha at tick {at}: {message['text']}")
        if after["tick"] != at or center(after) != 9 or not messages:
            raise RuntimeError("expected the standard demo layout and no other simultaneous inputs")
    finally:
        conn.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=7878)
    parser.add_argument("--actor", choices=["alpha", "beta"])
    parser.add_argument("--at", type=int)
    args = parser.parse_args()
    if args.actor:
        actor(args.actor, args.port, args.at)
        return
    # Alpha exits before beta even connects. The parent sees only the agreed tick.
    command = [sys.executable, __file__, "--port", str(args.port), "--actor"]
    at = int(subprocess.check_output(command + ["alpha"], text=True))
    print(f"alpha scheduled tick {at} and disconnected", flush=True)
    subprocess.run(command + ["beta", "--at", str(at)], check=True)


if __name__ == "__main__":
    main()
