"""Build the standalone RT06 regression driver from existing rlibs without Cargo."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--deps', type=Path, required=True, help='existing debug/deps directory')
    parser.add_argument('--old', nargs=2, metavar=('ZIP', 'SHA256'))
    parser.add_argument('--new', nargs=2, metavar=('ZIP', 'SHA256'))
    args = parser.parse_args()
    if os.name != 'nt' or (args.new and not args.old):
        parser.error('requires Windows x64; --new requires --old')
    deps = args.deps.resolve(strict=True)
    extern = []
    for name in ('anyhow', 'serde', 'serde_json', 'sha2', 'tempfile', 'zip'):
        libs = list(deps.glob(f'lib{name}-*.rlib'))
        if len(libs) != 1:
            parser.error(f'need one {name} rlib in {deps}, found {len(libs)}')
        extern.extend(['--extern', f'{name}={libs[0]}'])
    with tempfile.TemporaryDirectory(prefix='rt06-') as temp:
        folder = Path(temp)
        exe = folder / 'rt06.exe'
        subprocess.run(['rustc', '--edition=2024', str(Path(__file__).with_suffix('.rs')),
                        '-L', f'dependency={deps}', *extern, '-o', str(exe)], check=True)
        (folder / '.rt06-isolated').touch()
        env = dict(os.environ, LOCALAPPDATA=temp)
        packages = (args.old or []) + (args.new or [])
        subprocess.run([str(exe), *packages], env=env, check=True)


if __name__ == '__main__':
    main()
