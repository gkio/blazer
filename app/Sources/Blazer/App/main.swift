import AppKit
import BlazerDictation

runDictationCommand() // diagnostics (`--file x.wav`, `--perms`...): prints and exits; else returns

let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.mainMenu = MainMenu.make()
app.run()
