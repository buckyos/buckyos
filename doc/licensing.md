<!-- source: doc/zh_CN/licensing.md blob: d75d26ef8b6d62cb98a683fbfee614b26f2df4c4 -->
# Licenses and distribution materials

The first-party code in this repository is licensed under `AGPL-3.0-only`; the full standard text is in `LICENSE` in the root directory. The first-party code of the public repositories related to BuckyOS (`buckyos-base`, `cyfs-gateway`, `cyfs-ndn`, `buckyos-websdk`, `buckyos-client-libs`, `buckyos-devkit`) is licensed under `Apache-2.0`; private repositories are not covered by this open-source statement. `NOTICE` in the root directory lists the third-party source exceptions. Dependencies, copied third-party source code, fonts and standalone tools keep their original licenses; their licenses and copyright notices must not be rewritten in bulk.

## BuckyOS release packages

The build entry point `src/buckyos-build.py` (through `src/tools/prepare_licenses.py`) copies `LICENSE` and `NOTICE` from the root directory and the English version of this document (`doc/licensing.md`, named `SOURCE.md` in the package) into `src/rootfs/licenses/buckyos/`, and writes the source version record `source.json` there; after installation they are in `$BUCKYOS_ROOT/licenses/buckyos/`. The standalone Agent Daemon package also carries these materials; `build_aios` puts them into `/opt/buckyos/licenses/buckyos/` in the image.

The source version record states the Git commit of the packaging working tree and whether it has modifications. It does not automatically prove that prebuilt binaries passed in match that working tree (`scope: packaging_checkout`, `binary_source_verified: false`). The source link of a clean commit serves to locate that working tree. A build with uncommitted modifications must additionally provide the actual modified source; a commit link must not be passed off as the corresponding source. Binary publishers must also verify the build provenance, keep the Cargo/npm/Python lock results of that build, the actual commits of Git dependencies, the patches and the build scripts, and provide the complete corresponding source as the applicable licenses require. The source archive that GitHub generates automatically for a single repository does not include all Git dependencies and submodules.

When a modified version is offered to others as a network service, a way to obtain the corresponding source of the running version must be provided at a place visible to users, to satisfy section 13 of AGPLv3. The link must cover the actual modifications and must not merely point to the moving `main`. The installer agreement does not restrict the rights to copy, modify, distribute and so on that each open-source license grants.

## BuckyOS App

The first-party code of [BuckyOS App](https://github.com/buckyos/BuckyOSApp) is licensed under `Apache-2.0`, which applies to versions released after 0.7.1+build261219; that version and earlier releases stay under the license supplied with them. The app and the BuckyOS runtime are separate programs under separate licenses, and shipping them in one installer changes neither. The code they share comes from `buckyos-client-libs` (`Apache-2.0`).

Every build of the app generates a third-party list for its target platform, with the Rust, npm and native libraries it uses and their license texts. On every platform it can be read in the app under "Settings > About > Open source licenses". The macOS and mobile packages carry `LICENSE` and `NOTICE` in `licenses/`; on Windows, `licenses/buckyosapp/` in the app directory also carries the list as a file. The MPL-2.0 components are used unmodified, and the list begins with the addresses of their source code.

## Extension tool release packages

Before trimming the runtime files, `publish/exttool/ext-core/build.sh` collects each component's copyright and license texts, exact build metadata, source code, recipes and patches. The component inventory in `store/ext-core/LICENSES/` distinguishes binary download addresses from source materials and does not label a binary URL as source.

After the materials pass verification, the following are generated together for each platform:

- `ext-core-<version>-<platform>.tar.gz`: runtime files and license materials.
- `ext-core-<version>-<platform>-corresponding-source.tar.gz`: the matching source code and build materials.

Each platform entry in `manifest.json` records the path, size and SHA-256 of the source archive in `corresponding_source`. The runtime archive and the source archive carry the same `source-manifest.json`; the release process verifies that the two match and uploads the binaries together with the source archive to the release location of the same version. Where to obtain the source is described in `store/ext-core/LICENSES/SOURCE_CODE.md` inside the runtime archive.

When redistributing, you must keep the license and copyright notices and, at the same time, provide the source archive that matches the binaries you distribute. Merely passing on the original upstream home page or a binary download link does not satisfy the applicable obligation to provide source. The source archive must keep the third-party source code, patches and build configuration according to the actual recipes; the current `main` or a non-matching version must not be used instead. Tool packages released before corresponding source archives were included are not completed automatically; they must be rebuilt, verified and released as a new version.

The MPL parts keep their file-level licensing and source availability arrangements; the LGPL parts must additionally meet the applicable requirements for replacement, modification and relinking. GPL/AGPL standalone tools do not switch to the license of BuckyOS or of the installer because they are distributed in an aggregate.

Online items of extension packages (`online` in `ext-manifest.json`) are outside the scope of our distribution: the package records only the upstream's official address, SHA-256 and size, and after the package is installed the node downloads the item from upstream itself into `$BUCKYOS_ROOT/tools/online/<id>/`. The runtime archive, the `.pikg`, the offline package and the image do not include it, and the source archive and `LICENSES/` contain no materials for it either. At present the only online item is ext-core's `chromium` (Chrome for Testing, whose archive includes the closed-source Widevine CDM); its terms of use are a matter between the node's owner and Google.

## Release checks

First check the licenses and the package metadata, then run the relevant packaging tests and the checks on the actual archives. Make sure that the licenses and provenance records in the runtime archive fully match the released corresponding-source archive. Releasing an extension tool package that lacks required source code, license or patch materials is prohibited.

The official Pandoc binary is kept for now. Its complete static dependency source (the Haskell dependency closure and build plan that correspond to the official binary) has not been completed yet. The project has explicitly accepted this gap. It is recorded as `accepted_source_gaps` of the Pandoc component in `publish/exttool/ext-core/official-sources.json` (stating the gap, who accepted it and the date), no longer blocks release, and is published together with the manifest of each corresponding-source archive. Gaps that have not been explicitly accepted remain recorded in `unresolved_source_requirements` and block final archiving and release; source that contains only the main repository is never labeled complete.
