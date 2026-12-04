import json
from pathlib import Path

SCHEMA_DIR = Path(__file__).resolve().parent.parent / "schemas"

_TYPES = {
    "object": dict,
    "array": list,
    "string": str,
    "boolean": bool,
    "number": (int, float),
    "integer": int,
}


def load(name):
    return json.loads((SCHEMA_DIR / f"{name}.json").read_text(encoding="utf-8"))


def path_of(name):
    return SCHEMA_DIR / f"{name}.json"


def errors(value, schema, path="$", *, root=None):
    if root is None:
        root = schema
    if "$ref" in schema:
        return errors(value, root["$defs"][schema["$ref"].removeprefix("#/$defs/")], path, root=root)
    out = []
    kind = schema.get("type")
    if kind:
        ok = isinstance(value, _TYPES[kind])
        if kind in ("integer", "number") and isinstance(value, bool):
            ok = False
        if not ok:
            return [f"{path}: harus {kind}"]
    if "enum" in schema and value not in schema["enum"]:
        out.append(f"{path}: harus salah satu dari {schema['enum']}")
    if isinstance(value, str) and len(value) < schema.get("minLength", 0):
        out.append(f"{path}: string kosong")
    if isinstance(value, dict):
        props = schema.get("properties", {})
        out += [f"{path}.{k}: wajib ada" for k in schema.get("required", []) if k not in value]
        if schema.get("additionalProperties") is False:
            out += [f"{path}.{k}: properti tidak dikenal" for k in value if k not in props]
        for k, sub in props.items():
            if k in value:
                out += errors(value[k], sub, f"{path}.{k}", root=root)
    if isinstance(value, list):
        if len(value) < schema.get("minItems", 0):
            out.append(f"{path}: minimal {schema['minItems']} item")
        if "items" in schema:
            for i, v in enumerate(value):
                out += errors(v, schema["items"], f"{path}[{i}]", root=root)
    return out
