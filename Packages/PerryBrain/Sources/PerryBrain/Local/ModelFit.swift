import Foundation

public struct Chip: Equatable, Sendable {
    public enum Kind: Int, Sendable { case base, pro, max, ultra }

    public var generation: Int
    public var kind: Kind

    public init(generation: Int, kind: Kind) {
        self.generation = generation
        self.kind = kind
    }

    public init(brandString: String) {
        let words = brandString.split(separator: " ")
        guard let index = words.firstIndex(where: { $0.hasPrefix("M") && Int($0.dropFirst()) != nil }) else {
            self.init(generation: 0, kind: .base)
            return
        }
        let kind: Kind
        switch words.dropFirst(index + 1).first {
        case "Pro": kind = .pro
        case "Max": kind = .max
        case "Ultra": kind = .ultra
        default: kind = .base
        }
        self.init(generation: Int(words[index].dropFirst()) ?? 0, kind: kind)
    }
}

public struct MachineProfile: Equatable, Sendable {
    public enum PowerSource: Sendable { case ac, battery }

    public var memoryBytes: UInt64
    public var workingSetBytes: UInt64
    public var chip: Chip
    public var gpuCores: Int?
    public var powerSource: PowerSource
    public var lowPowerMode: Bool
    public var thermalState: ProcessInfo.ThermalState
    public var appleIntelligenceAvailable: Bool

    public init(
        memoryBytes: UInt64,
        workingSetBytes: UInt64,
        chip: Chip,
        gpuCores: Int?,
        powerSource: PowerSource,
        lowPowerMode: Bool,
        thermalState: ProcessInfo.ThermalState,
        appleIntelligenceAvailable: Bool
    ) {
        self.memoryBytes = memoryBytes
        self.workingSetBytes = workingSetBytes
        self.chip = chip
        self.gpuCores = gpuCores
        self.powerSource = powerSource
        self.lowPowerMode = lowPowerMode
        self.thermalState = thermalState
        self.appleIntelligenceAvailable = appleIntelligenceAvailable
    }
}

public struct ModelRung: Equatable, Sendable {
    public var name: String
    public var quant: String
    public var downloadGB: Double
    public var activeGB: Double
    public var compactActiveGB: Double?
    public var repo: String
    public var files: [String]

    public var id: String { "\(name)-\(quant)" }
    public var warmGB: Double { downloadGB }

    init(name: String, quant: String, downloadGB: Double, activeGB: Double, compactActiveGB: Double? = nil, repo: String, files: [String]) {
        self.name = name
        self.quant = quant
        self.downloadGB = downloadGB
        self.activeGB = activeGB
        self.compactActiveGB = compactActiveGB
        self.repo = repo
        self.files = files
    }

    public static let holo31_4B_Q4KM = ModelRung(
        name: "Holo-3.1-4B", quant: "Q4_K_M", downloadGB: 3.74, activeGB: 5.9, compactActiveGB: 4.6,
        repo: "mradermacher/Holo-3.1-4B-GGUF", files: ["Holo-3.1-4B.Q4_K_M.gguf", "Holo-3.1-4B.mmproj-f16.gguf"]
    )
    public static let guiOwl15_2B_Q4KM = ModelRung(
        name: "GUI-Owl-1.5-2B", quant: "Q4_K_M", downloadGB: 1.93, activeGB: 3.0,
        repo: "mradermacher/GUI-Owl-1.5-2B-Instruct-GGUF",
        files: ["GUI-Owl-1.5-2B-Instruct.Q4_K_M.gguf", "GUI-Owl-1.5-2B-Instruct.mmproj-f16.gguf"]
    )
}

public struct ModelOffer: Equatable, Sendable {
    public enum Size: CaseIterable, Sendable { case recommended, small }
    public enum Blocker: Equatable, Sendable {
        case memory
        case disk(neededGB: Double)
    }

    public var size: Size
    public var rung: ModelRung
    public var blocker: Blocker?
}

public enum ModelFit {
    public static let fitShare = 0.75

    public static let diskHeadroomGB = 2.0

    public static let lineup: [ModelRung] = [.holo31_4B_Q4KM, .guiOwl15_2B_Q4KM]

    public static func offers(profile: MachineProfile, freeDiskBytes: Int64) -> [ModelOffer] {
        zip(ModelOffer.Size.allCases, lineup).map { size, rung in
            let needed = rung.downloadGB + diskHeadroomGB
            let blocker: ModelOffer.Blocker? = if !fits(rung, on: profile) {
                .memory
            } else if needed * 1e9 > Double(freeDiskBytes) {
                .disk(neededGB: needed)
            } else {
                nil
            }
            return ModelOffer(size: size, rung: rung, blocker: blocker)
        }
    }

    public static func recommended(_ offers: [ModelOffer]) -> ModelOffer? {
        offers.first { $0.blocker == nil }
    }

    public static func fits(_ model: ModelRung, on profile: MachineProfile) -> Bool {
        let isSmallMac = Double(profile.memoryBytes) / Double(1 << 30) < 15.5
        let active = isSmallMac ? model.compactActiveGB ?? model.activeGB : model.activeGB
        return active * 1e9 <= fitShare * Double(profile.workingSetBytes)
    }
}
