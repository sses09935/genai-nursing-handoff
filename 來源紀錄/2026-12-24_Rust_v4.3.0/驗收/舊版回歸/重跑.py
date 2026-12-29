"""4.3.0 交班回歸。沿用上版 Rust 驗收器，僅在隔離目錄套用版本差異。"""
from argparse import ArgumentParser
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
OLD = HERE.parents[2] / "2026-12-16_Rust_v4.2.1/驗收/程式/瀏覽器驗收"
BASE = "bd98bc12abc932e70b71b8a01d34af9d802858dddf2bd4f0b7cc2d90fb3665c3"
PLANS = {
    "intake": ("--device", "both"),
    "handoff": ("--sizes", "17e-P,air11-L,closed-svh-P"),
    "peer": ("--device", "both"),
}


def files():
    return sorted([Path("Cargo.toml"), Path("Cargo.lock"), Path("fixtures/governance-4.2.0.json"),
                   *(f.relative_to(OLD) for f in (OLD / "src").rglob("*.rs"))])


def digest(root):
    h = sha256()
    for f in files():
        h.update(str(f).encode() + b"\0" + sha256((root / f).read_bytes()).digest())
    return h.hexdigest()


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["prepare", *PLANS, "verify"])
    parser.add_argument("work", type=Path)
    parser.add_argument("--site", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--port", type=int, default=19849)
    args = parser.parse_args()
    root = HERE.parents[3]
    work = args.work.resolve()
    require(not work.is_relative_to(root) and not root.is_relative_to(work), "請指定專案外的隔離目錄")
    require(digest(OLD) == BASE, "舊版驗收工具已變更，請重新核對版本")
    tool = work / "target/release/handoff-webcheck"
    source = work / "runner"
    env = os.environ.copy()
    env["PATH"] = str(Path.home() / ".cargo/bin") + os.pathsep + env["PATH"]
    env.update(CARGO_TARGET_DIR=str(work / "target"), CARGO_NET_OFFLINE="true",
               PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD="1")
    env.setdefault("PW_NODE_HOME", str(Path.home() / ".cache/codex-runtimes/codex-primary-runtime/dependencies/node"))
    for name in list(env):
        if name.startswith("HANDOFF_"):
            del env[name]

    def invoke(argv):
        subprocess.run(argv, check=True, cwd=source, env=env)

    if args.mode == "prepare":
        work.mkdir(mode=0o700, exist_ok=False)
        for f in files():
            target = source / f
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(OLD / f, target)
        require(digest(source) == BASE, "隔離副本不符")
        invoke(["/usr/bin/patch", "-p1", "-F0", "-i", HERE / "4.3.0.patch"])
        for action in ("test", "build"):
            invoke(["cargo", action, "--locked", "--release", "--offline"])
        (work / "build.json").write_text(json.dumps({
            "source": BASE, "adapter": sha256((HERE / "4.3.0.patch").read_bytes()).hexdigest(),
            "patched": digest(source), "binary": sha256(tool.read_bytes()).hexdigest()
        }, indent=2))
        return

    build = json.loads((work / "build.json").read_text())
    require(build["source"] == BASE and build["patched"] == digest(source)
            and build["adapter"] == sha256((HERE / "4.3.0.patch").read_bytes()).hexdigest()
            and build["binary"] == sha256(tool.read_bytes()).hexdigest(), "驗收器已變更")
    require(args.out is not None, "需要 --out 結果目錄")
    out = args.out.resolve()
    if args.mode != "verify":
        require(args.site is not None and not out.exists(), "需要解壓副本與全新的輸出目錄")
        site = args.site.resolve(strict=True)
        require(not site.is_relative_to(root) and not root.is_relative_to(site)
                and not out.is_relative_to(site) and not (site / "本機資料").exists(), "僅限獨立的分享版解壓目錄")
        require('version = "4.3.0"' in (site / "Cargo.toml").read_text(), "非 4.3.0 副本")
        invoke([tool, "--site", site, "--mode", args.mode, "--port", str(args.port),
                "--engine", "chrome", *PLANS[args.mode], "--out", out, "--shots", "none"])
    invoke([tool, "--verify", out])
    require(digest(OLD) == BASE, "舊驗收器來源有變動")


if __name__ == "__main__":
    main()
