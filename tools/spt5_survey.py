#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""SPT 5.0 只读取样（S1 调研工具，不是生产读写层）。

用仓库可用的 `python` 运行，只依赖标准库，不依赖 `python3`。
报告只记录结构、类型、计数和文件指纹，不记录昵称、账号或完整物品/玩家 id。
它不 import 业务代码、不启动游戏/服务器、不写入输入目录。

    python tools/spt5_survey.py --database <db> --profiles-dir <dir> \
        --models <models.json> --out <report.json>
    python tools/spt5_survey.py --selftest
"""
from __future__ import annotations

import argparse
import collections
import glob
import hashlib
import json
import os
import re
import sys

SCHEMA = 1
MONGO_ID = re.compile(r"^[0-9a-fA-F]{24}$")
SEMVER = re.compile(r"(\d+)\.(\d+)\.(\d+)")
GROUPS = ("Slots", "Grids", "StackSlots", "Chambers", "Cartridges", "ConflictingItems")


def read_json(path):
    with open(path, "rb") as fh:
        raw = fh.read()
    digest = hashlib.sha256(raw).hexdigest()
    return json.loads(raw.decode("utf-8-sig")), len(raw), digest


def jt(value):
    if value is None:
        return "null"
    if isinstance(value, bool):
        return "bool"
    if isinstance(value, int):
        return "int"
    if isinstance(value, float):
        return "float"
    if isinstance(value, str):
        return "str"
    if isinstance(value, list):
        return "array"
    if isinstance(value, dict):
        return "object"
    return type(value).__name__


def ordered(counter):
    return {k: counter[k] for k in sorted(counter)}


def record(fields, path, value):
    entry = fields.get(path)
    if entry is None:
        entry = fields[path] = {"seen": 0, "types": collections.Counter(), "null": 0}
    entry["seen"] += 1
    entry["types"][jt(value)] += 1
    if value is None:
        entry["null"] += 1
    return entry


def walk(value, path, fields, depth=0, max_depth=10):
    """Accumulate path -> seen/type counts. Dynamic MongoId map keys become <id>."""
    record(fields, path, value)
    if depth >= max_depth:
        return
    if isinstance(value, dict):
        for key, item in value.items():
            name = "<id>" if MONGO_ID.match(key) else key
            walk(item, path + "." + name, fields, depth + 1, max_depth)
    elif isinstance(value, list):
        for item in value:
            walk(item, path + "[]", fields, depth + 1, max_depth)


def freeze_fields(fields):
    return {
        path: {"seen": e["seen"], "types": ordered(e["types"]), "null": e["null"]}
        for path, e in sorted(fields.items())
    }


def child_fields(fields, base):
    prefix = base + "."
    return sorted(
        p[len(prefix):]
        for p in fields
        if p.startswith(prefix) and "." not in p[len(prefix):] and "[]" not in p[len(prefix):]
    )


def survey_database(db_dir):
    templates_dir = os.path.join(db_dir, "templates")
    items, size, digest = read_json(os.path.join(templates_dir, "items.json"))
    top_keys, types, proto, props, nested = (collections.Counter(), collections.Counter(), 0,
                                              collections.defaultdict(collections.Counter), {})
    non_object = non_props_object = 0
    group_items = collections.Counter()
    for _, tpl in items.items():
        if not isinstance(tpl, dict):
            non_object += 1
            continue
        top_keys.update(tpl.keys())
        if "_proto" in tpl:
            proto += 1
        p = tpl.get("_props")
        if not isinstance(p, dict):
            non_props_object += 1
            continue
        for key, value in p.items():
            props[key][jt(value)] += 1
        for group in GROUPS:
            value = p.get(group)
            if not isinstance(value, list):
                continue
            group_items[group] += 1
            for element in value:
                walk(element, group + "[]", nested, 0, 6)
    out = {
        "templatesSha256": digest,
        "itemsBytes": size,
        "rootEntries": sorted(os.listdir(db_dir)),
        "templateEntries": sorted(os.listdir(templates_dir)),
        "itemCount": len(items),
        "nonObjectItems": non_object,
        "nonObjectProps": non_props_object,
        "itemKeys": ordered(top_keys),
        "itemKeyTypes": {key: ordered(types_for(items, key)) for key in sorted(top_keys)},
        "typeCounts": dict(sorted(collections.Counter(
            str(t.get("_type")) for t in items.values() if isinstance(t, dict)).items())),
        "protoCount": proto,
        "propFields": {k: dict(sorted(v.items())) for k, v in sorted(props.items())},
        "propFieldCount": len(props),
        "groupItems": ordered(group_items),
        "nestedFields": freeze_fields(nested),
    }
    return out, items


def types_for(items, key):
    counter = collections.Counter()
    for tpl in items.values():
        if isinstance(tpl, dict) and key in tpl:
            counter[jt(tpl[key])] += 1
    return counter


def smembers(model):
    return {t["fullName"].rsplit(".", 1)[-1]: t for t in model["types"]}


def props_of(model_type):
    return {p["jsonName"]: p for p in model_type["properties"]
            if not p.get("ignored") and not p.get("extensionData")}


def allowed_types(prop, model):
    t = prop["type"]
    if t in ("Int32", "Int64", "Short", "UInt32", "UInt64"):
        return {"int"}
    if t in ("Double", "Single", "Float"):
        return {"int", "float"}
    if t in ("Boolean", "bool"):
        return {"bool"}
    if t in ("String", "MongoId"):
        return {"str"}
    if t in model["enums"]:
        return {"str", "int"}
    if t.startswith(("IEnumerable<", "List<", "HashSet<", "IList<", "ICollection<")):
        return {"array"}
    if t.startswith("Dictionary<"):
        return {"object"}
    if t.startswith(("DictionaryOrList<", "ListOrT<", "FloatOrIrregularFloatArray", "Object", "JsonNode")):
        return None
    return {"object"}


def compatibility(prop, observed, model):
    allowed = allowed_types(prop, model)
    if allowed is None:
        return []
    bad = {}
    for kind, count in observed.items():
        if kind == "null":
            if not prop.get("nullable") and count:
                bad[kind] = count
        elif kind not in allowed:
            bad[kind] = count
    return [{"jsonType": k, "count": v} for k, v in sorted(bad.items())]


def compare_keys(declared, ignored, actual):
    return {
        "declared": len(declared),
        "ignored": sorted(ignored),
        "modelOnly": sorted(set(declared) - set(actual)),
        "dataOnly": sorted(set(actual) - set(declared) - set(ignored)),
        "ignoredPresent": sorted(set(ignored) & set(actual)),
    }


def survey_models(models_path, db, profiles):
    model, size, digest = read_json(models_path)
    by_name = smembers(model)
    out = {"schema": model.get("schema"), "bytes": size, "sha256": digest,
           "source": model.get("source", {}), "types": len(model["types"]), "errors": model.get("errors", [])}
    out["fields"] = {}
    db_targets = {"TemplateItemProperties": "propFields", "TemplateItem": "itemKeys"}
    for short, actual_key in db_targets.items():
        mt = by_name.get(short)
        if not mt:
            out["fields"][short] = {"error": "model type not dumped"}
            continue
        if short == "TemplateItemProperties":
            declared, ignored = props_of(mt), {p["jsonName"] for p in mt["properties"] if p.get("ignored")}
            actual = db["propFields"]
        else:
            declared = props_of(mt)
            ignored = {p["jsonName"] for p in mt["properties"] if p.get("ignored")}
            actual = db["itemKeyTypes"]
        cmp = compare_keys(declared, ignored, actual)
        cmp["typeConflicts"] = [
            {"field": k, "modelType": declared[k]["type"], "nullable": declared[k]["nullable"],
             "observed": observed, "unexpected": bad}
            for k in sorted(actual) if k in declared
            for observed in [actual[k]]
            for bad in [compatibility(declared[k], observed, model)] if bad
        ]
        out["fields"][short] = cmp
    out["profileFields"] = {}
    if profiles:
        checks = {"SptProfile": "root", "Info": "info", "PmcData": "pmc",
                  "Characters": "characters", "Spt": "spt", "Upd": "upd", "Item": "item"}
        for short, tag in checks.items():
            mt = by_name.get(short)
            if not mt:
                continue
            declared = props_of(mt)
            ignored = {p["jsonName"] for p in mt["properties"] if p.get("ignored")}
            actual = updown_merged(profiles, tag)
            cmp = compare_keys(declared, ignored, actual)
            cmp["typeConflicts"] = [
                {"field": k, "modelType": declared[k]["type"], "nullable": declared[k]["nullable"],
                 "observed": actual[k], "unexpected": bad}
                for k in sorted(actual) if k in declared
                for bad in [compatibility(declared[k], actual[k], model)] if bad
            ]
            out["profileFields"][short] = cmp
    return out


def updown_merged(profiles, tag, prefix=None):
    keys = collections.Counter()
    kinds = collections.defaultdict(collections.Counter)
    for prof in profiles:
        direct = prof.get("direct", {})
        if tag in ("item", "upd", "pmc", "info", "root", "spt", "characters"):
            mapping = direct.get(tag, {})
            for key, types in mapping.items():
                for kind, count in types.items():
                    keys[key] += count
                    kinds[key][kind] += count
    return {k: dict(sorted(kinds[k].items())) for k in sorted(keys)}


def numeric(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def survey_inventory(inv, items, role):
    if not isinstance(inv, dict):
        return {"present": False}
    arr = inv.get("items") if isinstance(inv.get("items"), list) else []
    records = [x for x in arr if isinstance(x, dict)]
    ids = collections.Counter(x.get("_id") for x in records if isinstance(x.get("_id"), str))
    id_set = set(ids)
    out = {
        "inventoryKeys": sorted(inv.keys()),
        "anchorValues": {},
        "itemCount": len(arr), "dictItems": len(records),
        "duplicateIds": sum(n - 1 for n in ids.values() if n > 1),
        "missingOrNonStringId": sum(1 for x in records if not isinstance(x.get("_id"), str)),
        "itemFields": {},
        "templateMissing": 0, "templateNotObject": 0,
        "parents": {}, "reachability": {},
        "slots": {}, "slotLocation": {}, "locations": {},
        "updKeys": {}, "stack": {}, "repairable": {}, "armor": {},
    }
    for key, value in inv.items():
        if key == "items":
            continue
        if isinstance(value, str):
            out["anchorValues"][key] = {"type": "str", "exists": value in id_set}
        elif value is None:
            out["anchorValues"][key] = {"type": "null", "exists": False}
        else:
            out["anchorValues"][key] = {"type": jt(value), "nonEmpty": bool(value)}
    field_types = collections.defaultdict(collections.Counter)
    slot_counts, slot_loc = collections.Counter(), collections.defaultdict(collections.Counter)
    loc_types, loc_obj_fields, loc_strings = collections.Counter(), collections.defaultdict(collections.Counter), collections.Counter()
    parents_missing = dangling = valid = self_parent = 0
    parent_edges = collections.defaultdict(list)
    upd_keys = collections.defaultdict(lambda: collections.defaultdict(collections.Counter))
    upd_key_types = collections.defaultdict(collections.Counter)
    stack_checked = stack_bad = stack_zero = 0
    rep_fields = collections.defaultdict(collections.Counter)
    rep_seen = rep_bad_range = rep_zero = 0
    armor = collections.Counter(containers=0, children=0, declaredPlateSlots=0, filledPlateSlots=0,
                                missingPlateSlots=0, slotsRequired=0, filledRequiredSlots=0,
                                missingRequiredSlots=0, containersWithRepairable=0, childrenWithRepairable=0)
    for x in records:
        for k, v in x.items():
            field_types[k][jt(v)] += 1
        tpl = items.get(x.get("_tpl")) if isinstance(items, dict) else None
        if tpl is None:
            out["templateMissing"] += 1
        elif not isinstance(tpl, dict):
            out["templateNotObject"] += 1
        p = tpl.get("_props") if isinstance(tpl, dict) and isinstance(tpl.get("_props"), dict) else {}
        parent = x.get("parentId")
        xid = x.get("_id")
        if parent is None:
            parents_missing += 1
        elif parent == xid:
            self_parent += 1
        elif parent in id_set:
            valid += 1
            parent_edges[parent].append(xid)
        else:
            dangling += 1
        sid = x.get("slotId")
        if isinstance(sid, str):
            norm = "<numeric>" if sid.isdigit() else sid
        elif sid is None:
            norm = "<absent>"
        else:
            norm = "<%s>" % jt(sid)
        slot_counts[norm] += 1
        loc = x.get("location")
        loc_types[jt(loc)] += 1
        slot_loc[norm][jt(loc)] += 1
        if isinstance(loc, dict):
            for k, v in loc.items():
                loc_obj_fields[k][jt(v)] += 1
        elif isinstance(loc, str):
            if loc.isdigit():
                token = "<numeric-string>"
            elif MONGO_ID.match(loc):
                token = "<id-like>"
            elif len(loc) <= 24 and loc.replace("_", "").isalnum():
                token = loc
            else:
                token = "<other-string>"
            loc_strings[token] += 1
        upd = x.get("upd")
        if isinstance(upd, dict):
            for k, v in upd.items():
                upd_key_types[k][jt(v)] += 1
                if isinstance(v, dict):
                    for kk, vv in v.items():
                        upd_keys[k][kk][jt(vv)] += 1
                else:
                    upd_keys[k]["<scalar>"][jt(v)] += 1
        # Container/armor read-only observations against the target template.
        slots_model = p.get("Slots")
        plate_slots = [s.get("_name") for s in slots_model if isinstance(s, dict) and s.get("_isPlateSlot")] if isinstance(slots_model, list) else []
        if plate_slots or isinstance(upd, dict) and isinstance(upd.get("Repairable"), dict):
            rep = upd.get("Repairable") if isinstance(upd, dict) else None
            if isinstance(rep, dict):
                rep_seen += 1
                for k, v in rep.items():
                    rep_fields[k][jt(v)] += 1
                d, m = rep.get("Durability"), rep.get("MaxDurability")
                if numeric(d) and numeric(m) and (d < 0 or d > m):
                    rep_bad_range += 1
                if numeric(d) and d == 0:
                    rep_zero += 1
            if plate_slots:
                armor["containers"] += 1
                armor["declaredPlateSlots"] += len(plate_slots)
                armor["slotsRequired"] += sum(1 for s in slots_model if isinstance(s, dict) and s.get("_isPlateSlot") and s.get("_required") is True)
                kids = [c for c in records if c.get("parentId") == xid and isinstance(c.get("slotId"), str)]
                kid_slots = {c["slotId"] for c in kids}
                required = [s.get("_name") for s in slots_model
                            if isinstance(s, dict) and s.get("_isPlateSlot") and s.get("_required") is True]
                armor["filledPlateSlots"] += sum(1 for s in plate_slots if s in kid_slots)
                armor["missingPlateSlots"] += sum(1 for s in plate_slots if s not in kid_slots)
                armor["filledRequiredSlots"] += sum(1 for s in required if s in kid_slots)
                armor["missingRequiredSlots"] += sum(1 for s in required if s not in kid_slots)
                armor["children"] += len(kids)
                if isinstance(rep, dict):
                    armor["containersWithRepairable"] += 1
                for c in kids:
                    if isinstance(c.get("upd"), dict) and isinstance(c["upd"].get("Repairable"), dict):
                        armor["childrenWithRepairable"] += 1
        stack = upd.get("StackObjectsCount") if isinstance(upd, dict) else None
        if numeric(stack):
            stack_checked += 1
            if stack <= 0:
                stack_zero += 1
            smax = p.get("StackMaxSize")
            if numeric(smax) and stack > smax:
                stack_bad += 1
    # Reachability over parentId -> child edges, starting at records with no resolved parent.
    roots = [x.get("_id") for x in records if isinstance(x.get("_id"), str) and (x.get("parentId") not in id_set)]
    seen, todo = set(), list(roots)
    while todo:
        node = todo.pop()
        if node in seen:
            continue
        seen.add(node)
        todo.extend(parent_edges.get(node, []))
    out["parents"] = {"absent": parents_missing, "valid": valid, "self": self_parent,
                      "dangling": dangling, "roots": len(roots)}
    out["reachability"] = {"reachable": len(seen & id_set), "unreachable": len(id_set - seen)}
    out["itemFields"] = {k: ordered(v) for k, v in sorted(field_types.items())}
    out["slots"] = ordered(slot_counts)
    out["slotLocation"] = {k: ordered(v) for k, v in sorted(slot_loc.items())}
    out["locations"] = {"types": ordered(loc_types),
                        "objectFields": {k: ordered(v) for k, v in sorted(loc_obj_fields.items())},
                        "stringTokens": ordered(loc_strings)}
    out["updKeys"] = {k: {"types": ordered(upd_key_types[k]),
                          "children": {kk: ordered(vv) for kk, vv in sorted(v.items())}}
                      for k, v in sorted(upd_keys.items())}
    out["stack"] = {"numericCount": stack_checked, "nonPositive": stack_zero, "overTemplateMax": stack_bad}
    out["repairable"] = {"items": rep_seen, "fields": {k: ordered(v) for k, v in sorted(rep_fields.items())},
                         "outside0toMax": rep_bad_range, "zero": rep_zero}
    out["armor"] = dict(sorted(armor.items()))
    return out


def survey_profile(path, label, items):
    data, size, digest = read_json(path)
    fields = {}
    walk(data, "$", fields)
    version = data.get("spt", {}).get("version") if isinstance(data.get("spt"), dict) else None
    match = SEMVER.search(version) if isinstance(version, str) else None
    out = {"label": label, "bytes": size, "sha256": digest,
           # spt.version can contain a nickname and account id; never copy it raw.
           "versionFamily": ".".join(match.groups()) if match else None,
           "topKeys": child_fields(fields, "$"), "fields": freeze_fields(fields)}
    chars = data.get("characters") if isinstance(data.get("characters"), dict) else {}
    out["roleKeys"] = sorted(chars.keys())
    out["roles"] = {}
    direct = collections.defaultdict(lambda: collections.defaultdict(collections.Counter))
    direct["root"] = {k: collections.Counter({jt(v): 1}) for k, v in data.items()}
    if isinstance(data.get("info"), dict):
        direct["info"] = {k: collections.Counter({jt(v): 1}) for k, v in data["info"].items()}
    if isinstance(data.get("spt"), dict):
        direct["spt"] = {k: collections.Counter({jt(v): 1}) for k, v in data["spt"].items()}
    def bump_group(name, mapping):
        for key, value in mapping.items():
            direct[name][key][jt(value)] += 1
    bump_group("characters", chars)
    for role in ("pmc", "scav"):
        c = chars.get(role)
        if not isinstance(c, dict):
            out["roles"][role] = {"present": False}
            continue
        bump_group("pmc", c)
        inv = c.get("Inventory") if isinstance(c.get("Inventory"), dict) else {}
        invsum = survey_inventory(inv, items, role)
        for x in inv.get("items", []) if isinstance(inv.get("items"), list) else []:
            if not isinstance(x, dict):
                continue
            bump_group("item", x)
            if isinstance(x.get("upd"), dict):
                bump_group("upd", x["upd"])
        out["roles"][role] = summarize_character(c, invsum)
    out["direct"] = {
        name: {key: dict(counts) for key, counts in sorted(mapping.items())}
        for name, mapping in sorted(direct.items())
    }
    return out


def shape_brief(value, depth=0):
    """Small JSON-safe structural descriptor without scalar values (except counts)."""
    if isinstance(value, dict):
        # Instance ids never leave the tool: collapse MongoId map keys to <id>.
        sample, id_seen = {}, False
        for key, item in value.items():
            name = "<id>" if MONGO_ID.match(key) else key
            id_seen = id_seen or name == "<id>"
            sample.setdefault(name, item)
        keys = sorted(sample.keys())
        if depth >= 2:
            return {"type": "object", "keys": keys}
        if id_seen:
            keys = [k for k in keys if k != "<id>"] + (["<id>"] if id_seen else [])
        return {"type": "object", "keys": keys,
                "children": {k: shape_brief(sample[k], depth + 1) for k in keys[:24]}}
    if isinstance(value, list):
        items = collections.Counter(jt(v) for v in value)
        return {"type": "array", "length": len(value), "elementTypes": dict(sorted(items.items()))}
    if isinstance(value, str):
        return {"type": "str"}
    return {"type": jt(value)}


def summarize_character(character, inventory):
    keys = collections.Counter(jt(v) for v in character.values())
    shapes = {}
    for key in sorted(character):
        if key in ("Inventory", "Info", "Skills", "Stats", "Quests", "Achievements",
                   "TradersInfo", "Bonuses", "Hideout", "RepeatableQuests", "Notes",
                   "TaskConditionCounters", "InsuredItems", "Prestige"):
            value = character[key]
            item = shape_brief(value) if not isinstance(value, list) else shape_brief(value)
            if isinstance(value, list) and value and isinstance(value[0], dict):
                item["elementKeys"] = sorted({k for v in value if isinstance(v, dict) for k in v})
            elif isinstance(value, dict) and value:
                vals = list(value.values())
                item["valueTypes"] = dict(sorted(collections.Counter(jt(v) for v in vals).items()))
                if len(vals) <= 64 and all(isinstance(v, dict) for v in vals):
                    item["valueKeyUnion"] = sorted({k for v in vals for k in v})
            shapes[key] = item
    return {"keyTypes": dict(sorted(keys.items())), "keys": sorted(character),
            "shapes": shapes, "inventory": inventory}


def selftest():
    fields = {}
    walk({"a": True, "n": 1.5, "list": [{"k": None}], "0123456789abcdef01234567": {"x": 1}}, "$", fields)
    assert fields["$.n"]["types"] == {"float": 1}
    assert fields["$.a"]["types"] == {"bool": 1}
    assert fields["$.list[]"]["types"] == {"object": 1}
    assert "$.<id>.x" in fields and not any("0123456789abcdef" in p for p in fields)
    items = {"tpl": {"_props": {"StackMaxSize": 2, "Slots": [{"_name": "Front_plate", "_isPlateSlot": True, "_required": True}]}}}
    inv = {"items": [
        {"_id": "root", "_tpl": "tpl", "upd": {"Repairable": {"Durability": 5, "MaxDurability": 9}}},
        {"_id": "child", "_tpl": "tpl", "parentId": "root", "slotId": "Front_plate", "upd": {"StackObjectsCount": 3}},
        {"_id": "orphan", "_tpl": "unknown", "parentId": "missing"},
        {"_id": "cycle-a", "_tpl": "unknown", "parentId": "cycle-b"},
        {"_id": "cycle-b", "_tpl": "unknown", "parentId": "cycle-a"},
    ]}
    summary = survey_inventory(inv, items, "pmc")
    assert summary["itemCount"] == 5 and summary["duplicateIds"] == 0
    assert summary["parents"] == {"absent": 1, "valid": 3, "self": 0, "dangling": 1, "roots": 2}
    assert summary["reachability"] == {"reachable": 3, "unreachable": 2}
    assert summary["templateMissing"] == 3 and summary["stack"]["overTemplateMax"] == 1
    assert summary["armor"]["containers"] == 2 and summary["armor"]["filledPlateSlots"] == 1
    assert summary["armor"]["missingPlateSlots"] == 1 and summary["repairable"]["zero"] == 0

    # Repository fixture: a desensitized miniature of the structures observed in the real
    # 5.0 database/profile. It is intentionally separate from the CLI's real-input path.
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    fixture = os.path.join(root, "tests", "fixtures", "spt5")
    db, fixture_items = survey_database(os.path.join(fixture, "minimal-db"))
    assert db["itemCount"] == 4 and db["typeCounts"] == {"Item": 3, "Node": 1}
    assert db["propFields"]["armorClass"] == {"int": 1, "str": 1}
    assert db["groupItems"] == {"Grids": 1, "Slots": 1}
    assert db["nestedFields"]["Slots[]._props.filters[].Filter[]"]["types"] == {"str": 2}
    prof = survey_profile(os.path.join(fixture, "minimal-profile.json"), "profile-1", fixture_items)
    serialized = json.dumps(prof, ensure_ascii=False, sort_keys=True)
    assert prof["versionFamily"] == "5.0.0" and prof["roleKeys"] == ["pmc", "scav"]
    assert "SyntheticNickNotForReport" not in serialized and "version" not in prof
    inv = prof["roles"]["pmc"]["inventory"]
    assert inv["parents"] == {"absent": 2, "valid": 1, "self": 0, "dangling": 0, "roots": 2}
    assert inv["reachability"] == {"reachable": 3, "unreachable": 0}
    assert inv["stack"] == {"numericCount": 1, "nonPositive": 0, "overTemplateMax": 0}
    assert inv["repairable"]["items"] == 1 and inv["repairable"]["zero"] == 0
    assert inv["armor"] == {"children": 1, "childrenWithRepairable": 0, "containers": 1,
                            "containersWithRepairable": 1, "declaredPlateSlots": 2,
                            "filledPlateSlots": 1, "filledRequiredSlots": 1,
                            "missingPlateSlots": 1, "missingRequiredSlots": 0, "slotsRequired": 1}
    assert inv["slotLocation"]["<numeric>"] == {"object": 1} and inv["slots"]["<numeric>"] == 1
    return {"ok": True, "checks": 16}


def main(argv=None):
    parser = argparse.ArgumentParser(description="SPT 5.0 read-only structure survey")
    parser.add_argument("--database", help="SPT_Data/database directory (templates/items.json)")
    parser.add_argument("--profiles-dir", help="directory containing synthetic/test profiles")
    parser.add_argument("--models", help="Spt5ModelDump models.json")
    parser.add_argument("--out", help="write full sanitized JSON report here")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args(argv)
    if args.selftest:
        print(json.dumps(selftest(), sort_keys=True))
        return 0
    if not args.database and not args.profiles_dir:
        parser.error("--database or --profiles-dir is required")
    report = {"schema": SCHEMA, "tool": "tools/spt5_survey.py",
              "policy": {"readOnly": True, "valuesRecorded": False}}
    db, items = None, None
    if args.database:
        db, items = survey_database(args.database)
        report["database"] = db
    profiles = []
    if args.profiles_dir:
        paths = glob.glob(os.path.join(args.profiles_dir, "*.json"))
        paths.sort(key=lambda p: (os.path.getsize(p), p))
        for index, path in enumerate(paths):
            profiles.append(survey_profile(path, "profile-%d" % (index + 1), items))
        report["profiles"] = profiles
    if args.models:
        if db is None:
            parser.error("--models needs --database for template coverage")
        report["modelCompare"] = survey_models(args.models, db, profiles)
    text = json.dumps(report, ensure_ascii=False, sort_keys=True, indent=2) + "\n"
    if args.out:
        with open(args.out, "w", encoding="utf-8", newline="\n") as fh:
            fh.write(text)
    summary = {"schema": SCHEMA, "bytes": len(text.encode("utf-8"))}
    if db:
        summary.update({"itemTemplates": db["itemCount"], "templatesSha256": db["templatesSha256"],
                        "propFields": db["propFieldCount"]})
    if profiles:
        summary["profiles"] = [{"label": p["label"], "bytes": p["bytes"], "sha256": p["sha256"],
                                "versionFamily": p["versionFamily"]} for p in profiles]
    if "modelCompare" in report:
        mc = report["modelCompare"]
        summary["modelConflicts"] = {
            name: {"modelOnly": len(v.get("modelOnly", [])), "dataOnly": len(v.get("dataOnly", [])),
                   "typeConflicts": len(v.get("typeConflicts", []))}
            for name, v in list(mc.get("fields", {}).items()) + list(mc.get("profileFields", {}).items())
        }
    print(json.dumps(summary, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
