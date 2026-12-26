import Cocoa
import FinderSync

final class FinderSync: FIFinderSync {
    private static let archiveExtensions: Set<String> = [
        "zip", "rar", "7z", "tar", "gz", "tgz", "zst"
    ]

    private static let compoundArchiveSuffixes: [String] = [
        ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"
    ]

    private lazy var menuIcon: NSImage? = {
        guard let url = Bundle(for: FinderSync.self).url(forResource: "MenuIcon", withExtension: "png"),
              let img = NSImage(contentsOf: url) else {
            return nil
        }
        img.size = NSSize(width: 16, height: 16)
        img.isTemplate = false
        return img
    }()

    override init() {
        super.init()

        var roots: Set<URL> = [
            FileManager.default.homeDirectoryForCurrentUser,
            URL(fileURLWithPath: "/Volumes", isDirectory: true),
        ]

        // Also cover /tmp and any current mounted volumes explicitly
        if let mounted = FileManager.default.mountedVolumeURLs(
            includingResourceValuesForKeys: nil,
            options: [.skipHiddenVolumes]
        ) {
            for url in mounted {
                roots.insert(url)
            }
        }

        FIFinderSyncController.default().directoryURLs = roots
    }

    // MARK: - Context Menu

    override func menu(for menuKind: FIMenuKind) -> NSMenu? {
        guard menuKind == .contextualMenuForItems else {
            return nil
        }

        let selectedURLs = FIFinderSyncController.default().selectedItemURLs() ?? []
        guard !selectedURLs.isEmpty else {
            return nil
        }

        let menu = NSMenu(title: "RustyRAR")
        let rootItem = NSMenuItem(title: "RustyRAR", action: nil, keyEquivalent: "")
        rootItem.image = menuIcon

        let submenu = NSMenu(title: "RustyRAR")

        let archives = selectedURLs.filter { Self.isArchive($0) }
        let allArchives = archives.count == selectedURLs.count

        if allArchives {
            if selectedURLs.count == 1, let archive = selectedURLs.first {
                let folderName = Self.extractFolderName(for: archive)

                let openItem = makeItem(
                    title: "以 RustyRAR 開啟",
                    action: #selector(openWithRustyRAR(_:))
                )
                submenu.addItem(openItem)

                submenu.addItem(.separator())

                let extractToItem = makeItem(
                    title: "解壓縮到 \"\(folderName)/\"",
                    action: #selector(extractToFolder(_:))
                )
                submenu.addItem(extractToItem)

                let extractHereItem = makeItem(
                    title: "解壓縮至此",
                    action: #selector(extractHere(_:))
                )
                submenu.addItem(extractHereItem)
            } else {
                let extractToItem = makeItem(
                    title: "解壓縮到各自資料夾 (\(selectedURLs.count) 個)",
                    action: #selector(extractToFolder(_:))
                )
                submenu.addItem(extractToItem)

                let extractHereItem = makeItem(
                    title: "解壓縮至此 (\(selectedURLs.count) 個)",
                    action: #selector(extractHere(_:))
                )
                submenu.addItem(extractHereItem)
            }
        } else {
            let outputName = Self.defaultArchiveName(for: selectedURLs)
            let compressItem = makeItem(
                title: "壓縮為 \"\(outputName)\"",
                action: #selector(compressToZip(_:))
            )
            submenu.addItem(compressItem)

            if !archives.isEmpty {
                submenu.addItem(.separator())
                let extractHereItem = makeItem(
                    title: "解壓縮選取的壓縮檔至此 (\(archives.count) 個)",
                    action: #selector(extractSelectedArchivesHere(_:))
                )
                submenu.addItem(extractHereItem)
            }
        }

        rootItem.submenu = submenu
        menu.addItem(rootItem)
        return menu
    }

    // MARK: - Actions

    @objc private func openWithRustyRAR(_ sender: AnyObject?) {
        guard let url = FIFinderSyncController.default().selectedItemURLs()?.first else { return }
        openCustomURL(action: "open", items: [
            URLQueryItem(name: "path", value: url.path),
        ])
    }

    @objc private func extractHere(_ sender: AnyObject?) {
        let urls = FIFinderSyncController.default().selectedItemURLs() ?? []
        for url in urls where Self.isArchive(url) {
            openCustomURL(action: "extract", items: [
                URLQueryItem(name: "mode", value: "here"),
                URLQueryItem(name: "path", value: url.path),
            ])
        }
    }

    @objc private func extractToFolder(_ sender: AnyObject?) {
        let urls = FIFinderSyncController.default().selectedItemURLs() ?? []
        for url in urls where Self.isArchive(url) {
            openCustomURL(action: "extract", items: [
                URLQueryItem(name: "mode", value: "to-folder"),
                URLQueryItem(name: "path", value: url.path),
            ])
        }
    }

    @objc private func extractSelectedArchivesHere(_ sender: AnyObject?) {
        let urls = FIFinderSyncController.default().selectedItemURLs() ?? []
        for url in urls where Self.isArchive(url) {
            openCustomURL(action: "extract", items: [
                URLQueryItem(name: "mode", value: "here"),
                URLQueryItem(name: "path", value: url.path),
            ])
        }
    }

    @objc private func compressToZip(_ sender: AnyObject?) {
        let urls = FIFinderSyncController.default().selectedItemURLs() ?? []
        guard !urls.isEmpty else { return }
        let parent = urls[0].deletingLastPathComponent()
        let outputName = Self.defaultArchiveName(for: urls)
        let outputURL = Self.uniqueOutputURL(in: parent, baseName: outputName)
        var items = [URLQueryItem(name: "output", value: outputURL.path)]
        for url in urls {
            items.append(URLQueryItem(name: "input", value: url.path))
        }
        openCustomURL(action: "create", items: items)
    }

    // MARK: - Helpers

    private func makeItem(title: String, action: Selector) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: "")
        item.target = self
        item.image = menuIcon
        return item
    }

    private func openCustomURL(action: String, items: [URLQueryItem]) {
        var components = URLComponents()
        components.scheme = "rustyrar"
        components.host = action
        components.queryItems = items
        guard let url = components.url else {
            NSLog("RustyRARFinderSync: failed to build custom URL for \(action)")
            return
        }
        NSWorkspace.shared.open(url)
    }

    private func hostAppURL() -> URL? {
        // Extension sits at: RustyRAR.app/Contents/PlugIns/RustyRARFinderSync.appex
        let extensionURL = Bundle(for: FinderSync.self).bundleURL
        let appURL = extensionURL
            .deletingLastPathComponent() // PlugIns
            .deletingLastPathComponent() // Contents
            .deletingLastPathComponent() // RustyRAR.app
        guard appURL.pathExtension == "app" else { return nil }
        return appURL
    }

    private static func isArchive(_ url: URL) -> Bool {
        let lower = url.lastPathComponent.lowercased()
        if compoundArchiveSuffixes.contains(where: { lower.hasSuffix($0) }) {
            return true
        }
        let ext = url.pathExtension.lowercased()
        return archiveExtensions.contains(ext)
    }

    private static func extractFolderName(for url: URL) -> String {
        let name = url.lastPathComponent
        let lower = name.lowercased()
        for suffix in compoundArchiveSuffixes {
            if lower.hasSuffix(suffix) {
                return String(name.dropLast(suffix.count))
            }
        }
        let base = url.deletingPathExtension().lastPathComponent
        return base.isEmpty ? name : base
    }

    private static func defaultArchiveName(for urls: [URL]) -> String {
        if urls.count == 1, let first = urls.first {
            var isDir: ObjCBool = false
            FileManager.default.fileExists(atPath: first.path, isDirectory: &isDir)
            let stem = isDir.boolValue ? first.lastPathComponent : first.deletingPathExtension().lastPathComponent
            let clean = stem.isEmpty ? first.lastPathComponent : stem
            return "\(clean).zip"
        }
        let parentName = urls[0].deletingLastPathComponent().lastPathComponent
        let clean = parentName.isEmpty ? "Archive" : parentName
        return "\(clean).zip"
    }

    private static func uniqueOutputURL(in directory: URL, baseName: String) -> URL {
        let candidate = directory.appendingPathComponent(baseName)
        if !FileManager.default.fileExists(atPath: candidate.path) {
            return candidate
        }
        let ext = candidate.pathExtension
        let stem = candidate.deletingPathExtension().lastPathComponent
        for i in 2...999 {
            let name = ext.isEmpty ? "\(stem) (\(i))" : "\(stem) (\(i)).\(ext)"
            let next = directory.appendingPathComponent(name)
            if !FileManager.default.fileExists(atPath: next.path) {
                return next
            }
        }
        return candidate
    }
}
