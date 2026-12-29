import CryptoKit
import Foundation

guard let encoded = ProcessInfo.processInfo.environment["SPARKLE_PUBLIC_KEY"],
      let bytes = Data(base64Encoded: encoded),
      let key = try? Curve25519.Signing.PublicKey(rawRepresentation: bytes),
      let signature = Data(base64Encoded: CommandLine.arguments[2]),
      let file = try? Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]),
                           options: .mappedIfSafe),
      key.isValidSignature(signature, for: file) else {
    exit(1)
}
