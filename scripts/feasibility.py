"""Feasibility runner: starts ComfyUI headless, runs workflow templates, reports time and peak VRAM per node.

Usage: feasibility.py REPORT.json JOB [JOB...]
A JOB is "workflow:key=value;key=value". The value @last is the image from the previous job.
"as=NAME" stores the job's first image as an input, so that later jobs can use image=NAME.png.
"lora=file.safetensors*0.8" adds a LoRA and may be repeated; they stack in order.
"""
import asyncio, glob, json, os, signal, socket, sys, time, uuid
from pathlib import Path

import aiohttp

ROOT = Path(__file__).resolve().parent.parent
# LP_ENGINE_BASE: a folder of its own, so that a localpipe that is running is not disturbed.
BASE = Path(os.environ.get("LP_ENGINE_BASE") or ROOT / "runtime" / "comfy")
ENGINE = ROOT / "runtime" / "ComfyUI"


def gpu_dir():
    cards = [Path(p).parent for p in glob.glob("/sys/class/drm/card*/device/mem_info_vram_total")]
    return max(cards, key=lambda c: int((c / "mem_info_vram_total").read_text()))


GPU = gpu_dir()


def vram_gb():
    return int((GPU / "mem_info_vram_used").read_text()) / 1e9


def prepare_base():
    for d in ("input", "output", "temp", "user", "custom_nodes"):
        (BASE / d).mkdir(parents=True, exist_ok=True)
    link = BASE / "models"
    if not link.exists():
        link.symlink_to(ROOT / "models", target_is_directory=True)
    nodes = BASE / "custom_nodes" / "localpipe_nodes"
    if not nodes.exists():
        nodes.symlink_to(ROOT / "python" / "nodes" / "localpipe_nodes", target_is_directory=True)


def add_lora(wf, index, value):
    """Chain a LoraLoader behind the workflow's LoRA slot and point all consumers at it."""
    name, _, strength = value.partition("*")
    slot, node = wf["lora_slot"], f"lora_{index}"
    old_model, old_clip = slot["model"], slot["clip"]
    for n in wf["graph"].values():
        for key, link in n["inputs"].items():
            if link == old_model:
                n["inputs"][key] = [node, 0]
            elif link == old_clip:
                n["inputs"][key] = [node, 1]
    s = float(strength or 1.0)
    wf["graph"][node] = {"class_type": "LoraLoader", "inputs": {
        "model": old_model, "clip": old_clip, "lora_name": name, "strength_model": s, "strength_clip": s}}
    slot["model"], slot["clip"] = [node, 0], [node, 1]


def load_job(spec, last):
    name, _, args = spec.partition(":")
    wf = json.loads((ROOT / "workflows" / f"{name}.json").read_text())
    for pair in filter(None, args.split(";")):
        key, value = pair.split("=", 1)
        if key == "lora":
            add_lora(wf, sum(n.startswith("lora_") for n in wf["graph"]), value)
            continue
        if key == "as":
            wf["as"] = value
            continue
        node, field = wf["params"][key]
        if value == "@last":
            value = last
        elif isinstance(wf["graph"][node]["inputs"][field], int):
            value = int(value)
        elif isinstance(wf["graph"][node]["inputs"][field], float):
            value = float(value)
        wf["graph"][node]["inputs"][field] = value
    return name, wf


async def run_job(session, url, spec, last):
    name, wf = load_job(spec, last)
    client, stats, current = uuid.uuid4().hex, {}, None
    result = {"job": spec, "status": "unknown"}
    done = asyncio.Event()

    async def sample():
        while not done.is_set():
            if current:
                s = stats[current]
                s["peak_vram_gb"] = max(s["peak_vram_gb"], vram_gb())
            await asyncio.sleep(0.05)

    async with session.ws_connect(f"{url}/ws?clientId={client}", max_msg_size=0) as ws:
        start = time.monotonic()
        async with session.post(f"{url}/prompt", json={"prompt": wf["graph"], "client_id": client}) as r:
            body = await r.json()
        if "prompt_id" not in body:
            return {**result, "status": "rejected", "error": body}, last
        pid = body["prompt_id"]
        sampler = asyncio.create_task(sample())
        began = start
        async for msg in ws:
            if msg.type != aiohttp.WSMsgType.TEXT:
                if msg.type in (aiohttp.WSMsgType.CLOSED, aiohttp.WSMsgType.ERROR):
                    break
                continue
            ev = json.loads(msg.data)
            data = ev.get("data", {})
            if data.get("prompt_id") not in (None, pid):
                continue
            if ev["type"] == "executing":
                now = time.monotonic()
                if current:
                    stats[current]["seconds"] += now - began
                began, current = now, data.get("node")
                if current:
                    stats.setdefault(current, {"seconds": 0.0, "peak_vram_gb": 0.0})
            elif ev["type"] == "execution_error":
                result.update(status="error", error={k: data.get(k) for k in ("node_id", "node_type", "exception_type", "exception_message")},
                              traceback=data.get("traceback"))
                break
            elif ev["type"] == "execution_success":
                result["status"] = "ok"
                break
        else:
            pass
        if result["status"] == "unknown":
            result.update(status="engine_died", error=f"connection lost while running {current}")
        if current:
            stats[current]["seconds"] += time.monotonic() - began
        result["seconds"] = round(time.monotonic() - start, 1)
        done.set()
        await sampler
    result["nodes"] = {k: {"seconds": round(v["seconds"], 2), "peak_vram_gb": round(v["peak_vram_gb"], 2)} for k, v in stats.items()}
    result["peak_vram_gb"] = max((v["peak_vram_gb"] for v in result["nodes"].values()), default=0)
    if result["status"] == "ok":
        async with session.get(f"{url}/history/{pid}") as r:
            outputs = (await r.json())[pid]["outputs"]
        files = [str(BASE / x.get("type", "output") / x.get("subfolder", "") / x["filename"])
                 for o in outputs.values() for v in o.values() if isinstance(v, list) for x in v if isinstance(x, dict) and "filename" in x]
        result["files"] = files
        images = [f for f in files if f.endswith(".png") and not Path(f).name.startswith("guide")]
        if images:
            target = BASE / "input" / (f"{wf['as']}.png" if "as" in wf else Path(images[0]).name)
            target.write_bytes(Path(images[0]).read_bytes())
            last = target.name
    return result, last


async def main():
    # Without this, "timeout" would end the script but leave the engine running.
    asyncio.get_running_loop().add_signal_handler(signal.SIGTERM, asyncio.current_task().cancel)
    report_path, jobs = Path(sys.argv[1]), sys.argv[2:]
    prepare_base()
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    env = dict(os.environ)
    env.setdefault("HIPBLAS_WORKSPACE_CONFIG", ":65536:8")
    log_path = report_path.with_suffix(".engine.log")
    args = [sys.executable, str(ENGINE / "main.py"), "--listen", "127.0.0.1", "--port", str(port), "--base-directory", str(BASE),
            "--disable-auto-launch", "--disable-all-custom-nodes", "--whitelist-custom-nodes", "localpipe_nodes", "--offline", "--reserve-vram", "1.5",
            *env.get("LP_ENGINE_ARGS", "").split()]
    report = {"engine_args": args[1:], "idle_vram_gb": round(vram_gb(), 2), "jobs": []}
    with open(log_path, "wb") as log:
        proc = await asyncio.create_subprocess_exec(*args, stdout=log, stderr=log, env=env, cwd=ENGINE, start_new_session=True)
        try:
            url, start = f"http://127.0.0.1:{port}", time.monotonic()
            async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=None)) as session:
                while True:
                    if proc.returncode is not None:
                        sys.exit(f"Engine exited with {proc.returncode}, see {log_path}")
                    try:
                        async with session.get(f"{url}/system_stats") as r:
                            report["system"] = (await r.json())["system"].get("pytorch_version")
                            break
                    except aiohttp.ClientError:
                        await asyncio.sleep(0.25)
                    if time.monotonic() - start > 120:
                        sys.exit(f"Engine did not start in 120 s, see {log_path}")
                report["startup_seconds"] = round(time.monotonic() - start, 1)
                last = None
                for spec in jobs:
                    res, last = await run_job(session, url, spec, last)
                    report["jobs"].append(res)
                    report_path.write_text(json.dumps(report, indent=2))
                    print(f"{res['status']:8} {res.get('seconds')} s, peak {res.get('peak_vram_gb')} GB  {spec[:70]}", flush=True)
                    if res["status"] == "engine_died":
                        break
        finally:
            if proc.returncode is None:
                os.killpg(proc.pid, signal.SIGTERM)
                try:
                    await asyncio.wait_for(proc.wait(), 20)
                except asyncio.TimeoutError:
                    os.killpg(proc.pid, signal.SIGKILL)
                    await proc.wait()
    return 0 if all(j["status"] == "ok" for j in report["jobs"]) else 1


sys.exit(asyncio.run(main()))
