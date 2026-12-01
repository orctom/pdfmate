tag_name = $(shell git describe --tags --abbrev=0)
version  = v${shell date '+%y.%m.%d'}

help:
	@grep -B1 -E "^[a-zA-Z0-9_-]+\:([^\=]|$$)" Makefile \
	 | grep -v -- -- \
	 | sed 'N;s/\n/###/' \
	 | sed -n 's/^#: \(.*\)###\(.*\):.*/\2###\1/p' \
	 | column -t  -s '###'

#: fmt
fmt:
	cargo fmt

#: build for macos
build-mac:
	bash ./scripts/dist-macos.sh

#: build for windows
build-win:
	cargo build --release

#: build for linux
build-linux:
	-cargo install cargo-deb --locked || true
	cargo deb

#: create git tag with the version number
tag:
	-git tag -d ${version}
	-git push -d origin ${version}
	git tag ${version}
	git push origin ${version}

