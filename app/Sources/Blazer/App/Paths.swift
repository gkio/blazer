import Foundation

/// Where Blazer reads its configuration and keeps its data.
///
/// The config follows the XDG convention (`$XDG_CONFIG_HOME/blazer`, else
/// `~/.config/blazer`) so it can live in a dotfiles repo; `BLAZER_CONFIG`
/// overrides the file. Data (usage history, caches) lives in Application
/// Support under the bundle identifier.
nonisolated struct Paths: Sendable {
    let configFile: URL
    let dataDirectory: URL

    static func resolve(environment: [String: String] = ProcessInfo.processInfo.environment) -> Paths {
        let home = FileManager.default.homeDirectoryForCurrentUser
        let configFile = environment["BLAZER_CONFIG"].map { URL(filePath: $0) }
            ?? environment["XDG_CONFIG_HOME"].map { URL(filePath: $0).appending(path: "blazer/config.toml") }
            ?? home.appending(path: ".config/blazer/config.toml")
        let support = URL.applicationSupportDirectory
            .appending(path: Bundle.main.bundleIdentifier ?? ProcessInfo.processInfo.processName)
        return Paths(configFile: configFile, dataDirectory: support)
    }
}
