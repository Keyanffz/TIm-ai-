import json
import re
from pathlib import Path


def route_shape(url):
    return re.sub(r"\$?\{[^}]+\}|:[A-Za-z_]\w*", "{}", url.strip("/"))


def errors(endpoints):
    problems, seen = [], set()
    for endpoint in endpoints:
        method, url = endpoint["method"], endpoint["path"]
        key = method, url
        if not url.startswith("/") or "?" in url or "#" in url or any(c.isspace() for c in url):
            problems.append(f"path harus absolut tanpa query atau fragmen: {url!r}")
        if key in seen:
            problems.append(f"endpoint ganda: {method} {url}")
        seen.add(key)
        for side in ("request", "response"):
            fields = [field["name"] for field in endpoint[side]]
            if len(fields) != len(set(fields)):
                problems.append(f"{method} {url}: nama field {side} ganda")
        components = [binding["component"] for binding in endpoint["bindings"]]
        if len(components) != len(set(components)):
            problems.append(f"{method} {url}: binding komponen ganda")
        for binding in endpoint["bindings"]:
            literal, public = route_shape(binding["path_literal"]), route_shape(url)
            if literal != public and public != f"api/{literal}":
                problems.append(f"{method} {url}: path_literal berbeda untuk {binding['component']}")
    return problems


def read(repo, relative):
    root = Path(repo).resolve()
    path = (root / relative).resolve()
    if Path(relative).is_absolute() or not path.is_relative_to(root) or any(
        part in (".git", ".tim-ai") or part.startswith(".env") for part in path.relative_to(root).parts
    ):
        raise ValueError("path kontrak harus menunjuk berkas proyek yang boleh dibaca")
    return path.read_text(encoding="utf-8")


def check(endpoints, repos):
    reports = []
    for endpoint in endpoints:
        method, url = endpoint["method"], endpoint["path"]
        for binding in endpoint["bindings"]:
            component = binding["component"]
            prefix = f"{component}: {method} {url}"
            try:
                repo = repos[component]
                code = read(repo, binding["source"])
                literal = re.escape(binding["path_literal"])
                route = re.search(rf"(['\"`]){literal}\1", code)
                if not route or not re.search(rf"\b{method}\b", code[max(0, route.start() - 120):route.end() + 120], re.IGNORECASE):
                    raise ValueError(f"method atau path literal tidak ditemukan di {binding['source']}")
                manifest = json.loads(read(repo, binding["manifest"]))
                matches = [entry for entry in manifest["endpoints"] if entry["method"] == method and entry["path"] == url]
                if len(matches) != 1:
                    raise ValueError(f"harus ada satu endpoint yang cocok di {binding['manifest']}")
                for side in ("request", "response"):
                    fields = matches[0][side]
                    expected = {f["name"]: f for f in endpoint[side]}
                    if len(fields) != len(expected) or {f["name"]: f for f in fields} != expected:
                        raise ValueError(f"skema {side} berbeda di {binding['manifest']}")
            except (OSError, ValueError, KeyError, TypeError) as err:
                reports.append({"binding": prefix, "status": "fail", "detail": str(err)})
            else:
                reports.append({"binding": prefix, "status": "pass", "detail": f"{binding['source']} + {binding['manifest']}"})
    return reports
