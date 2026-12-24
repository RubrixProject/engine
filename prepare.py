"""Materialize immutable Rubrix dependencies beside this clone. Requires Python 3.11+."""
# Managed from rubrix/templates/managed. This file must work without the integrated tool.
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tomllib

HERE = Path(__file__).resolve().parent
NAME = "engine"
# Include SDK where tests compile games, and Engine where helpers must be built.
NEEDS = {"contracts": (), "sdk": ("contracts",), "engine": ("contracts", "sdk"),
         "launcher": ("contracts", "engine"), "studio": ("contracts", "sdk", "engine"),
         "games": ("contracts", "sdk")}
NEEDS["workspace"] = tuple(NEEDS)
ORG = "RubrixProject"
LOCK = "workspace.lock" if NAME == "workspace" else "sources.json"


def git(folder, *args):
    return sp.check_output(["git", "-C", folder, *args], text=True, timeout=300).strip()


def valid(component, pins):
    if not isinstance(pins, dict) or set(pins) != set(NEEDS[component]):
        raise ValueError(f"{component}: expected sources {NEEDS[component]}, got {pins}")
    for name, revision in pins.items():
        if not isinstance(revision, str) or not re.fullmatch("[0-9a-f]{40}", revision):
            raise ValueError(f"{name}: expected full commit ID")
    return {name: pins[name] for name in NEEDS[component]}


def read(folder=HERE, component=NAME, review=False):
    if review:
        return valid(component, json.loads((folder/"preview/review.json").read_text()))
    if component == "workspace":
        return valid(component, tomllib.loads((folder/"workspace.lock").read_text())["revisions"])
    return valid(component, json.loads((folder/"sources.json").read_text()))


def source(name, mirror):
    return str(mirror.resolve()/name) if mirror else f"https://github.com/{ORG}/{name}.git"


def latest(component, mirror=None):
    pins = {}
    for name in NEEDS[component]:
        line = git(HERE, "ls-remote", "--exit-code", source(name, mirror), "refs/heads/main")
        pins[name] = line.split()[0]
    return valid(component, pins)


def ensure(folder, name, rev, mirror, local=False):
    if folder.is_symlink():
        raise ValueError(f"refusing symbolic link {folder}")
    if not folder.exists() and not local:
        # Never reset someone else's checkout. Fetch exactly the selected commit.
        folder.mkdir()
        git(folder, "init", "-q", "-b", "main")
        git(folder, "remote", "add", "origin", source(name, mirror))
        git(folder, "fetch", "-q", "--no-tags", "--depth=1", "origin", rev)
        git(folder, "switch", "-q", "-C", "main", "FETCH_HEAD")
    if not (folder/".git").exists() or Path(git(folder,"rev-parse","--show-toplevel")).resolve()!=folder.resolve():
        raise ValueError(f"{name}: need a separate Git checkout at {folder}")
    now = git(folder, "rev-parse", "HEAD")
    if not local and (now != rev or git(folder, "status", "--porcelain")):
        raise ValueError(f"{name}: need clean {rev}, found {now}. Use a fresh parent or --local {name} to opt in.")
    print(name, now, "(local override)" if local else "", flush=True)


def coherent(pins, root):
    for name in pins:
        for dep, rev in read(root/name, name).items():
            if pins.get(dep) != rev:
                raise ValueError(f"{name} requires {dep} {rev}, candidate has {pins.get(dep)}. Update {name} first.")


def prepare(component, pins, root, mirror=None, local=()):
    for name, rev in valid(component, pins).items():
        ensure(root/name, name, rev, mirror, name in local)
    if component == "workspace" and not local:
        coherent(pins, root)


def write(pins):
    pins = valid(NAME, pins)
    if NAME == "workspace":
        # The only writer remains dev lock write, on clean main branches.
        sp.run([sys.executable,HERE/"tool/dev.py","lock","write"],cwd=HERE,check=True)
    else:
        (HERE/LOCK).write_text(json.dumps(pins,indent=2)+"\n",newline="\n")
    if read() != pins:
        raise ValueError("written lock differs from the tested set")


def checks():
    def run(*cmd, cwd=HERE, env=None):
        sp.run(cmd, cwd=cwd, env=env, check=True)
    if NAME == "workspace":
        if HERE.name != "workspace":
            raise ValueError("clone rubrix as workspace in a clean parent")
        dev = [sys.executable,HERE/"tool/dev.py"]
        run(*dev,"bootstrap","--install")
        run(sys.executable,HERE/"preview/workflows.py","--check")
        run(*dev,"verify")
        return
    if not (HERE/"README.md").is_file() or not (HERE/"LICENSING.md").is_file():
        raise ValueError("missing README or licensing information")
    version=tomllib.loads((HERE/"rust-toolchain.toml").read_text())["toolchain"]["channel"]
    target = "wasm32-unknown-unknown"
    installed = sp.run(["rustup","target","list","--toolchain",version,"--installed"],
                       cwd=HERE,capture_output=True,text=True)
    if installed.returncode or target not in installed.stdout.splitlines():
        run("rustup","toolchain","install",version,"--profile","minimal","--component","clippy,rustfmt",
            "--target",target,"--no-self-update")
    env=dict(os.environ,CARGO_TARGET_DIR=str(HERE/"target"),CARGO_PROFILE_DEV_DEBUG="line-tables-only",
             CARGO_PROFILE_TEST_DEBUG="0",CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-Ctarget-feature=+simd128")
    def cargo(*args,cwd=HERE):
        run("cargo",*args,env=env,cwd=cwd)
    # --all crosses repository boundaries into path dependencies (including their tests).
    metadata = json.loads(sp.check_output(["cargo","metadata","--no-deps","--format-version","1"], cwd=HERE, env=env))
    packages = [p["name"] for p in metadata["packages"] if p["id"] in metadata["workspace_members"]]
    if not packages:
        raise ValueError("no local crates to verify")
    cargo("fmt","--check",*[a for package in packages for a in ("-p",package)])
    cargo("clippy","--locked","--workspace","--all-targets","--","-D","warnings")
    cargo("build","--locked","--workspace")
    if NAME in ("sdk","games"):
        cargo("build","--locked","--release","--workspace","--lib","--target",target)
    if NAME == "studio":
        cargo("build","--locked","--release","--target",target,"-p","explorer",cwd=HERE.parent/"sdk")
        cargo("build","--locked","--workspace",*[a for n in ("render","game-host","player","run-game","session")
                                                    for a in ("--bin",n)],cwd=HERE.parent/"engine")
    cargo("test","--locked","--workspace")


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mirror",type=Path,help="local parent of immutable source repositories")
    parser.add_argument("--local",choices=NEEDS[NAME],action="append",default=[],help="use an existing checkout as-is")
    parser.add_argument("--check",action="store_true",help="build and test after preparing sources")
    mode=parser.add_mutually_exclusive_group()
    mode.add_argument("--review",action="store_true",help="use an explicit pre-integration workspace set")
    mode.add_argument("--propose",action="store_true",help="resolve merged heads in an isolated checkout")
    mode.add_argument("--candidate",help="JSON source set supplied by the update job")
    args=parser.parse_args()
    if args.review and NAME!="workspace": parser.error("--review is for the workspace")
    if args.local and (args.propose or args.candidate is not None or os.getenv("GITHUB_ACTIONS")):
        parser.error("local overrides cannot be recorded by automation")
    if args.propose or args.candidate is not None:
        pins=latest(NAME,args.mirror) if args.propose else valid(NAME,json.loads(args.candidate))
        if pins == read():
            print("Already current")
            return
        prepare(NAME,pins,HERE.parent,args.mirror)
        write(pins)
        if os.getenv("GITHUB_OUTPUT"):
            value=json.dumps(pins,separators=(",",":"))
            with open(os.environ["GITHUB_OUTPUT"],"a") as out:
                print("pins="+value,"id="+hashlib.sha256(value.encode()).hexdigest()[:16],sep="\n",file=out)
    else:
        prepare(NAME,read(review=args.review),HERE.parent,args.mirror,args.local)
    if args.check:
        checks()


if __name__=="__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, sp.SubprocessError) as error:
        sys.exit(f"{NAME}: {error}")
