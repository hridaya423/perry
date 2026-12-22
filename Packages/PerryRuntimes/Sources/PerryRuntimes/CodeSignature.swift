import Foundation
import Security

/// Who signed a command line tool. The basic check reads the signature and not all 200 MB of the file, which is the
/// difference between 10 ms and most of a second.
public enum CodeSignature {
    public static func isOpenAI(_ executable: URL) -> Bool {
        matches(executable, "identifier codex and anchor apple generic and certificate leaf[subject.OU] = \"2DC432GLL2\"")
    }

    public static func isAnthropic(_ executable: URL) -> Bool {
        matches(executable, "identifier \"com.anthropic.claude-code\" and anchor apple generic and certificate leaf[subject.OU] = \"Q6L2SF6YDW\"")
    }

    private static func matches(_ executable: URL, _ text: String) -> Bool {
        var code: SecStaticCode?
        var requirement: SecRequirement?
        let resolved = executable.resolvingSymlinksInPath().standardizedFileURL
        guard SecStaticCodeCreateWithPath(resolved as CFURL, SecCSFlags(), &code) == errSecSuccess, let code,
              SecRequirementCreateWithString(text as CFString, SecCSFlags(), &requirement) == errSecSuccess, let requirement
        else { return false }
        return SecStaticCodeCheckValidity(code, SecCSFlags(rawValue: kSecCSBasicValidateOnly), requirement) == errSecSuccess
    }
}
