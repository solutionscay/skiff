import CryptoKit
import Foundation

guard CommandLine.arguments.count == 4,
      let bytes = Data(base64Encoded: CommandLine.arguments[3]),
      let key = try? Curve25519.Signing.PublicKey(rawRepresentation: bytes),
      let signature = Data(base64Encoded: CommandLine.arguments[2]),
      let file = try? Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]),
                           options: .mappedIfSafe),
      key.isValidSignature(signature, for: file) else {
    exit(1)
}
