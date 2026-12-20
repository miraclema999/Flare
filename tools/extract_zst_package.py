"""Safely extract a trusted-location MSYS2 package into a workspace directory."""

import os
import sys
import tarfile

import zstandard


def main():
    archive, destination = sys.argv[1], sys.argv[2]
    destination = os.path.abspath(destination)
    with open(archive, "rb") as raw:
        with zstandard.ZstdDecompressor().stream_reader(raw) as stream:
            with tarfile.open(fileobj=stream, mode="r|") as package:
                for member in package:
                    target = os.path.abspath(os.path.join(destination, member.name))
                    if os.path.commonpath([destination, target]) != destination:
                        raise ValueError("package member escapes destination")
                    if member.isdir():
                        os.makedirs(target, exist_ok=True)
                    elif member.isfile():
                        os.makedirs(os.path.dirname(target), exist_ok=True)
                        source = package.extractfile(member)
                        with open(target, "wb") as output:
                            output.write(source.read())


main()
