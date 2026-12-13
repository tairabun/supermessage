// Regenerates the decoder fixtures in this directory with Apple's own archivers, the way Messages
// writes `message.attributedBody` (NSArchiver typedstream) and `message.payload_data`
// (NSKeyedArchiver). Run from this directory: `swift generate.swift` (NSArchiver is deprecated).
import Foundation

func body(_ runs: [(String, [String: Any])]) -> NSAttributedString {
    let string = NSMutableAttributedString()
    for (text, attributes) in runs {
        string.append(NSAttributedString(string: text, attributes: attributes.reduce(into: [:]) {
            $0[NSAttributedString.Key($1.key)] = $1.value
        }))
    }
    return string
}

let part = "__kIMMessagePartAttributeName"
let fixtures: [String: Data] = [
    "text.typedstream": NSArchiver.archivedData(withRootObject: body([
        ("Hello from typedstream", [part: 0]),
    ])),
    "attachment.typedstream": NSArchiver.archivedData(withRootObject: body([
        ("\u{FFFC}", [part: 0, "__kIMFileTransferGUIDAttributeName": "at_0_photo"]),
        ("Look at this", [part: 1]),
    ])),
    "link.typedstream": NSArchiver.archivedData(withRootObject: body([
        ("see ", [part: 0]),
        ("https://example.com/a", [part: 0, "__kIMLinkAttributeName": NSURL(string: "https://example.com/a")!]),
    ])),
    "mention.typedstream": NSArchiver.archivedData(withRootObject: body([
        ("\u{FFFC}", [part: 0, "__kIMFileTransferGUIDAttributeName": "at_0_photo"]),
        ("Héy 👋 ", [part: 1]),
        ("Alex", [part: 1, "__kIMMentionConfirmedMention": "+15555550101"]),
        (", look", [part: 1]),
    ])),
    "url_preview.plist": try! NSKeyedArchiver.archivedData(withRootObject: [
        "richLinkMetadata": [
            "title": "Example page",
            "siteName": "Example",
            "URL": NSURL(string: "https://example.com/page")!,
            "originalURL": NSURL(string: "https://example.com/page")!,
        ],
    ] as NSDictionary, requiringSecureCoding: false),
]
for (name, data) in fixtures {
    try! data.write(to: URL(fileURLWithPath: name))
}
