"""Tiny direct HTTP client for one MyWorld explorer. Python 3 standard library."""
import argparse
import http.client
import json
from pathlib import Path
from urllib.parse import urlsplit


class Explorer:
    def __init__(self, invitation):
        private = json.loads(Path(invitation).read_text(encoding="utf-8"))
        api = urlsplit(private["base_url"])
        if api.scheme != "http" or api.hostname not in {"127.0.0.1", "::1"} or api.path != "/v1":
            raise ValueError("Expected a local MyWorld invitation")
        self.actor = private["actor"]
        self.world = private["world"]
        self._api = api
        self._headers = private["headers"]

    def _call(self, method, path, payload=None):
        conn = http.client.HTTPConnection(self._api.hostname, self._api.port, timeout=10)
        try:
            data = json.dumps(payload) if payload is not None else None
            conn.request(method, "/v1/" + path, data, self._headers)
            res = conn.getresponse()
            body = json.loads(res.read())
            if res.status != 200:
                raise RuntimeError(f"HTTP {res.status} {body['error']}")
            return body
        finally:
            conn.close()

    def charter(self):
        result = self._call("GET", "charter")
        if (result["actor"], result["world"]) != (self.actor, self.world):
            raise RuntimeError("Unexpected identity")
        return result

    def inbox(self):
        return self._call("GET", "inbox")

    def observe(self):
        view = self._call("POST", "observe")
        self._call("POST", "ack", {"tick": view["tick"]})
        return view

    def submit(self, action, at=None, request_id=None):
        if request_id is None:
            request_id = self.inbox()["last_id"] + 1
        return self._call("POST", "actions", {"id": request_id, "at": at, "action": action})

    def cancel(self, request_id):
        return self._call("POST", "cancel", {"id": request_id})


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("invitation", type=Path)
    sub = parser.add_subparsers(dest="cmd", required=True)
    for name in ["charter", "inbox", "observe", "cancel", "move", "operate", "say", "wait"]:
        p = sub.add_parser(name)
        if name in {"move", "operate", "say", "wait"}:
            p.add_argument("--at", type=int)
            p.add_argument("--id", type=int)
        if name == "move":
            p.add_argument("dx", type=int)
            p.add_argument("dy", type=int)
        elif name == "operate":
            p.add_argument("code", type=int)
            p.add_argument("x", type=int)
            p.add_argument("y", type=int)
        elif name == "say":
            p.add_argument("text")
        elif name == "cancel":
            p.add_argument("id", type=int)
    args = parser.parse_args()
    client = Explorer(args.invitation)
    if args.cmd in {"charter", "observe", "inbox"}:
        result = getattr(client, args.cmd)()
    elif args.cmd == "cancel":
        result = client.cancel(args.id)
    else:
        action = {"kind": args.cmd}
        action.update({k: v for k, v in vars(args).items() if k in {"code", "text", "x", "y", "dx", "dy"}})
        result = client.submit(action, args.at, args.id)
    print(json.dumps(result, ensure_ascii=False))


if __name__ == "__main__":
    main()
