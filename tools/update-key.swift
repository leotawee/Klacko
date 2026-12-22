// Ed25519 key for release updates. The private half never leaves this Mac.
//   swift tools/update-key.swift keygen        create the key (once) and print the public half
//   swift tools/update-key.swift sign <file>   write <file>.sig
import CryptoKit
import Foundation

let keyFile = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".config/thock/update.key")
let args = CommandLine.arguments.dropFirst()

func load() throws -> Curve25519.Signing.PrivateKey {
    try .init(rawRepresentation: Data(contentsOf: keyFile))
}

switch args.first {
case "keygen":
    if !FileManager.default.fileExists(atPath: keyFile.path) {
        try FileManager.default.createDirectory(at: keyFile.deletingLastPathComponent(), withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        guard FileManager.default.createFile(atPath: keyFile.path, contents: Curve25519.Signing.PrivateKey().rawRepresentation,
                                             attributes: [.posixPermissions: 0o600]) else { exit(1) }
    }
    print(try load().publicKey.rawRepresentation.base64EncodedString())
case "sign" where args.count == 2:
    let file = URL(fileURLWithPath: args.last!)
    try load().signature(for: Data(contentsOf: file)).write(to: file.appendingPathExtension("sig"))
default:
    print("usage: update-key.swift keygen | sign <file>")
    exit(2)
}
