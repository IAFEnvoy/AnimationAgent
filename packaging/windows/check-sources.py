"""Verify a downloaded media-sources artifact without extracting or executing it."""
import argparse
import hashlib
from pathlib import Path
import tarfile
import zipfile

HERE = Path(__file__).resolve().parent


def require(ok, message):
    if not ok:
        raise ValueError(message)


def verify(path):
    versions = (HERE / 'ffmpeg/versions.txt').read_text().splitlines()
    pins = dict(line.split() for line in versions if len(line.split()) == 2)
    pins = {key.lower(): value for key, value in pins.items()}
    pins['recipe'] = next(line for line in versions if line.startswith('Build recipe ')).split()[2].split('/')[-1]
    for name, prefix in [(path, 'media-sources artifact sha256 '), (HERE / 'ffmpeg/ffmpeg.exe', 'FFmpeg EXE sha256 ')]:
        expected = next(line[len(prefix):] for line in versions if line.startswith(prefix))
        with name.open('rb') as file:
            require(hashlib.file_digest(file, 'sha256').hexdigest() == expected, f'Hash mismatch: {name}')
    with zipfile.ZipFile(path) as z:
        checks = {name: digest for digest, name in (line.split() for line in z.read('SHA256SUMS').decode().splitlines())}
        require(set(checks) == {f'{name}.tar.gz' for name in pins}, 'Missing or unexpected dependency')
        require(sorted(z.namelist()) == sorted([*checks, 'SHA256SUMS', 'versions.txt']), 'Unexpected archive contents')
        actual = z.read('versions.txt').decode().splitlines()
        require(actual == versions[:len(pins)-1], 'Build versions differ')
        for name, rev in pins.items():
            archive = name + '.tar.gz'
            with z.open(archive) as f:
                require(hashlib.file_digest(f, 'sha256').hexdigest() == checks[archive], archive)
            with z.open(archive) as f, tarfile.open(fileobj=f, mode='r|gz') as tar:
                commit = tar.pax_headers.get('comment', '')
                require(commit.startswith(rev), f'{name}: expected {rev}, got {commit}')
                count = 0
                recipe = False
                for entry in tar:
                    require(entry.name.split('/')[0] == name, entry.name)
                    count += entry.isfile()
                    recipe |= entry.name == 'recipe/util/animation-agent.sh' and entry.size > 0
                require(count and (name != 'recipe' or recipe), archive)
                print(name, commit, count, 'files')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('artifact', type=Path)
    verify(parser.parse_args().artifact)
