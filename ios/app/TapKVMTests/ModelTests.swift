import Foundation
import Testing
@testable import TapKVM

@MainActor
struct ListTests {
    let b = Bench()
    var m: AppModel { b.m }

    @Test func aSavedBoxIsNotAlsoNearby() async {
        b.e.answer("nearby", #"[{"name":"rack","address":"192.0.2.5"},{"name":"new","address":"192.0.2.9:443"}]"#)
        await m.poll()
        #expect(m.boxes.map(\.name) == ["rack", "den"])
        #expect(m.nearby.map(\.name) == ["new"])
    }

    @Test func addShowsTheCertificateThenAsksToSignIn() async {
        await m.add(" 192.0.2.9 ")
        #expect(m.sheet == .trust(Trust(address: "192.0.2.9", contact: .success(Contact(name: "rack", fingerprint: "abab", reported: "AB:AB")))))
        #expect(b.e.calls("trust").isEmpty, "nothing is trusted before the person says so")
        await m.accept()
        #expect(b.e.calls("trust") == ["trust address=192.0.2.9 fingerprint=abab name=rack"])
        #expect(m.sheet == .signIn(SignIn(address: "192.0.2.9", name: "rack")))
    }

    @Test func aCertificateThatDiffersCannotBeAccepted() async {
        b.e.answer("contact", #"{"name":"rack","fingerprint":"abab","reported":"cdcd"}"#)
        await m.add("192.0.2.9")
        await m.accept()
        #expect(b.e.calls("trust").isEmpty)
    }

    @Test func aBoxWithAnotherCertificateIsRefused() async {
        b.e.answer("trust", "This box is saved with another certificate.")
        await m.add("192.0.2.9")
        await m.accept()
        #expect(m.sheet == nil)
        #expect(m.note == "This box is saved with another certificate.")
    }

    @Test func aBoxIsAddedOnce() async {
        await m.poll()
        await m.add("192.0.2.5")
        #expect(m.note == "This box is already on the list.")
        #expect(b.e.calls("contact").isEmpty)
    }

    @Test func signInKeepsTheFormOpenWhenItFails() async {
        b.e.answer("boxes", two.replacingOccurrences(of: "true", with: "false"))
        await m.poll()
        m.open(m.boxes[0])
        #expect(m.sheet == .signIn(SignIn(address: "192.0.2.5:443", name: "rack")))
        await m.signIn(user: "ann", password: "", code: "")
        #expect(b.e.calls("signIn").isEmpty)
        b.e.answer("signIn", "Wrong password.")
        await m.signIn(user: " ann ", password: "x", code: "")
        #expect(m.sheet == .signIn(SignIn(address: "192.0.2.5:443", name: "rack", error: "Wrong password.")))
        b.e.answer("signIn", "")
        await m.signIn(user: "ann", password: "x", code: "")
        #expect(m.sheet == nil)
        #expect(m.note == "Signed in to rack.")
    }

    @Test func aCodeOpensThePairing() async {
        m.code("hello")
        #expect(m.note == "Not a pairing code.")
        m.code("tapkvm://pair", fromOtherApp: true)
        guard case .pair(let p) = m.sheet else { return #expect(Bool(false), "no pairing sheet") }
        #expect(p.fromOtherApp && p.link.code == "123456")
        await m.pair()
        #expect(m.sheet == nil)
        #expect(m.note == "Paired with rack.")
    }

    @Test func aFailedPairingSaysWhy() async {
        b.e.answer("pair", #"{"error":"The code is too old."}"#)
        m.code("tapkvm://pair")
        await m.pair()
        guard case .pair(let p) = m.sheet else { return #expect(Bool(false), "no pairing sheet") }
        #expect(!p.busy && p.error == "The code is too old.")
    }

    @Test func aStoppedPairingAddsNoBox() async {
        b.e.answer("pair", #"{"stopped":"rack"}"#)
        m.code("tapkvm://pair")
        await m.pair()
        #expect(m.note?.hasPrefix("The pairing with rack was stopped.") == true)
    }

    @Test func aBoxNeedsAName() async {
        await m.poll()
        m.edit(m.boxes[0])
        await m.saveEdit(name: "  ", tunnel: "")
        #expect(b.e.calls("edit").isEmpty)
        await m.saveEdit(name: "shed", tunnel: " kvm.example.com ")
        #expect(b.e.calls("edit") == ["edit address=192.0.2.5:443 name=shed tunnel=kvm.example.com"])
        #expect(m.note == "Saved shed.")
    }

    @Test func theFirstStartShowsThePermissionsOnce() async {
        m.firstStart()
        #expect(m.screen == .permissions(first: true))
        await m.back()
        #expect(m.screen == .boxes)
        m.firstStart()
        #expect(m.screen == .boxes)
    }

    @Test func theBoxGetsDeviceDetailsOnlyAfterAConsent() async {
        b.prefs.put("share-details", "yes") // the one switch of 1.7.1 promised that the box forgets
        m.chooseShareDetails(true)
        #expect(!m.shareDetails, "no box is open")
        await b.watching()
        let told = { self.b.e.calls("shareDetails").last }
        #expect(!m.shareDetails && told() == "shareDetails on=false")
        m.chooseShareDetails(true)
        #expect(told() == "shareDetails on=true")
        await m.back()
        m.open(m.boxes[1])
        #expect(told() == "shareDetails on=false", "the other box has its own")
        await m.back()
        m.open(m.boxes[0])
        #expect(m.shareDetails && told() == "shareDetails on=true")
        m.chooseShareDetails(false)
        #expect(told() == "shareDetails on=false", "the box deletes them")
    }

    @Test func choicesAreKept() {
        m.chooseTheme(.dark)
        m.chooseDecoding(.software)
        let again = AppModel(engine: b.e, prefs: b.prefs)
        #expect(again.theme == .dark && again.decoding == .software)
        #expect(inUse(StreamInfo()) == nil)
        var failed = StreamInfo()
        failed.decoder = "OpenH264 (software). The hardware failed: no picture came"
        #expect(inUse(failed) == "In use now: OpenH264 (software). The hardware failed: no picture came")
        #expect(b.e.calls("videoDecoding").last == "videoDecoding choice=Software")
    }
}

@MainActor
struct ViewerTests {
    let b = Bench()
    var m: AppModel { b.m }
    private var mouse: [String] { b.e.calls("pointer") + b.e.calls("moved") }

    @Test func withoutControlNothingGoesToTheSource() async {
        await b.watching()
        m.click(0.5, 0.5, 2)
        m.drag(0.5, 0.5, held: true)
        m.moveBy(0.5, 0.5, held: true)
        m.wheel(0.5, 0.5, 1)
        m.key("Enter")
        #expect(!m.sendTyped("a"), "the field keeps the text")
        m.sendText("abc")
        m.sendSpecial(1)
        m.playMacro("Open menu")
        #expect(m.note == takeControlFirst)
        #expect((mouse + ["key", "typed", "text", "sendSpecial", "playMacro"].flatMap(b.e.calls)).isEmpty)
    }

    @Test func aClickGoesDownAndUp() async {
        await b.watching()
        await b.inControl()
        m.tap(0.25, 0.5)
        #expect(mouse == ["pointer buttons=1 wheel=0 x=0.25 y=0.5", "pointer buttons=0 wheel=0 x=0.25 y=0.5"])
    }

    @Test func aRelativeMouseMovesByWholePixels() async {
        await b.watching()
        await b.inControl(#""mouse":"relative""#)
        m.moveBy(0.0004, 0, held: false)
        m.moveBy(0.0004, 0, held: false)
        m.moveBy(0.1, -0.1, held: true)
        m.click(0.5, 0.5, 2)
        m.wheel(0.5, 0.5, -1)
        #expect(mouse == ["0 0 0 0", "0 1 0 0", "1 128 -72 0", "2 0 0 0", "0 0 0 0", "0 0 0 -1"].map {
            let n = $0.split(separator: " ")
            return "moved buttons=\(n[0]) dx=\(n[1]) dy=\(n[2]) wheel=\(n[3])"
        })
    }

    @Test func aTypedTextGoesOnlyWithSend() async {
        await b.watching()
        await b.inControl()
        m.toggleHeld("ShiftLeft")
        #expect(m.sendTyped("hello"))
        #expect(b.e.calls("typed") == [#"typed held=["ShiftLeft"] text=hello"#])
        #expect(m.held.isEmpty, "a held key counts for one text")
        #expect(m.sendTyped(""))
        #expect(b.e.calls("key") == ["key code=Enter held=[]"], "Send in an empty field is Enter")
    }

    @Test func whatTheSourceFeelsAtOnceIsAskedFirst() async {
        await b.watching()
        await b.inControl()
        m.sendSpecial(1)
        m.sendSpecial(0)
        #expect(b.e.calls("sendSpecial") == ["sendSpecial index=1"])
        m.confirmed()
        m.confirmed()
        #expect(b.e.calls("sendSpecial") == ["sendSpecial index=1", "sendSpecial index=0"])
        m.askPowerButton()
        m.closeSheet()
        #expect(b.e.calls("power").isEmpty)
        m.askPowerButton()
        m.confirmed()
        #expect(b.e.calls("power") == ["power action=press"])
        m.askMouseType(relative: false)
        #expect(m.sheet == nil, "it is absolute already")
        m.askMouseType(relative: true)
        m.confirmed()
        #expect(b.e.calls("tune") == ["tune mouse=relative"])
    }

    @Test func theQualityComesFromTheBox() async {
        await b.watching()
        #expect(m.stream.quality == nil)
        await b.stream(#""controller":"ann","quality":{"may":true,"auto":false,"level":1,"levels":["best","small"]}"#)
        #expect(m.stream.quality == Quality(may: true, auto: false, level: 1, levels: ["best", "small"]))
        #expect(takeLabel(m.stream) == "Take over from ann")
        m.chooseQuality(0)
        m.chooseQuality(nil)
        #expect(b.e.calls("tune") == ["tune quality=0", "tune quality=auto"])
    }

    @Test func eachBoxKeepsItsPictureSize() async {
        await b.watching()
        m.chooseFit(.crop)
        await m.back()
        m.open(m.boxes[1])
        #expect(m.fit == .stretch)
        await m.back()
        m.open(m.boxes[0])
        #expect(m.fit == .crop)
    }

    @Test func theBackgroundGivesControlBackAndTheStreamComesBack() async {
        await b.watching()
        await b.inControl()
        await m.stopped()
        #expect(b.e.calls("control") == ["control take=false"])
        #expect(b.e.calls("close").count == 1)
        await m.started()
        #expect(b.e.calls("open").count == 2)
        await m.started()
        #expect(b.e.calls("open").count == 2, "once")
    }

    @Test func backLeavesFullScreenThenTheBox() async {
        await b.watching()
        m.toggleFullScreen()
        #expect(m.fullScreen && m.dock)
        m.hideDock()
        m.tap(0.5, 0.5)
        #expect(m.dock, "a tap brings the controls back")
        await m.back()
        #expect(!m.fullScreen && m.screen.watching != nil)
        await m.back()
        #expect(m.screen == .boxes)
    }
}

@MainActor
struct SoundTests {
    let b = Bench()
    var m: AppModel { b.m }
    private var told: String? { b.e.calls("sound").last }

    @Test func eachBoxKeepsItsOwnVolumeAndMute() async {
        await b.watching()
        #expect(told == "sound on=true volume=100")
        m.changeVolume(10, done: false)
        await m.back()
        m.open(m.boxes[0])
        #expect(m.volume == 100, "a slider that still moves is not saved")
        m.changeVolume(40, done: true)
        await m.back()
        m.open(m.boxes[1])
        #expect(m.volume == 100)
        m.toggleMute()
        await m.back()
        m.open(m.boxes[0])
        #expect(told == "sound on=true volume=40" && !m.muted)
        await m.back()
        m.open(m.boxes[1])
        #expect(m.muted)
    }

    @Test func aRemovedBoxLeavesNoVolume() async {
        await b.watching()
        m.changeVolume(10, done: true)
        await m.back()
        m.open(.remove(address: "192.0.2.5:443", name: "rack"))
        await m.remove()
        m.open(m.boxes[0])
        #expect(m.volume == 100)
    }

    @Test func volumeZeroIsNoSoundAndUnmuteGivesSound() async {
        await b.watching()
        m.changeVolume(0, done: true)
        #expect(told == "sound on=false volume=0")
        m.toggleMute()
        m.toggleMute()
        #expect(told == "sound on=true volume=50")
        m.changeVolume(900, done: true)
        #expect(m.volume == 100)
    }

    @Test func aSilentStreamDoesNotStopTheMusicOfTheDevice() async {
        await b.watching()
        await b.stream(#""playing":false"#)
        #expect(b.speaker.isEmpty)
        await b.stream(#""playing":true"#)
        await m.poll()
        #expect(b.speaker == ["take"], "asked once")
        await m.back()
        #expect(b.speaker == ["take", "leave"])
    }

    @Test func aCallPausesTheSoundAndItComesBack() async {
        await b.watching()
        await b.stream(#""playing":true"#)
        m.focus(.paused)
        #expect(told == "sound on=false volume=100" && !m.muted)
        m.focus(.gained)
        #expect(told == "sound on=true volume=100")
    }

    @Test func anotherAppOrTheHeadphonesMuteThisStreamOnly() async {
        for (f, why) in [(AppModel.Focus.lost, "Another app plays now."), (.unplugged, "The headphones are out.")] {
            await b.watching()
            await b.stream(#""playing":true"#)
            m.focus(f)
            #expect(m.muted && m.note?.hasPrefix(why) == true && b.speaker.last == "leave")
            await m.back()
            m.open(m.boxes[0])
            #expect(!m.muted, "the choice of the person counts again")
            await m.back()
        }
    }

    @Test func noSoundStartsDuringACall() async {
        b.free = false
        await b.watching()
        await b.stream(#""playing":true"#)
        await m.poll()
        #expect(m.muted && b.speaker == ["take"], "it does not ask again and again")
    }
}

@MainActor
struct CaptureTests {
    let b = Bench()
    var m: AppModel { b.m }
    private let done = #"{"files":["/done/a.mkv"],"sound":true,"error":null}"#

    @Test func theNameIsTheLocalTime() {
        #expect(captureName(Date(timeIntervalSince1970: 1_798_675_774.446), TimeZone(secondsFromGMT: 0)!) == "tapkvm-2026-12-31_00-09-34-446")
    }

    @Test func aSnapshotNeedsAPicture() async {
        await b.watching()
        await m.snapshot()
        #expect(b.pictures.count == 1 && m.note == "Snapshot saved in Photos.")
        b.why = "The device is full."
        await m.snapshot()
        #expect(m.note == "The snapshot is not saved: The device is full.")
        b.e.answer("stream", #"{"state":"Connecting…"}"#)
        await m.poll()
        await m.snapshot()
        #expect(m.note == "No picture to save yet." && b.pictures.count == 2)
    }

    @Test func aRecordingIsKeptWhenItStops() async {
        await b.watching()
        await m.toggleRecording()
        #expect(b.e.calls("record").count == 1)
        await b.stream(#""recording":3"#)
        b.e.answer("stopRecording", done)
        await m.toggleRecording()
        #expect(b.videos == ["/done/a.mkv"] && m.stream.recording == nil)
        #expect(m.note == "Recording saved in Photos.")
    }

    @Test func leavingAndTheBackgroundKeepTheRecording() async {
        await b.watching()
        await b.stream(#""recording":9"#)
        b.e.answer("stopRecording", done)
        await m.back()
        #expect(b.videos.count == 1)
        m.open(m.boxes[0])
        await m.poll()
        b.e.answer("stopRecording", done)
        await m.stopped()
        #expect(b.videos.count == 2)
    }

    @Test func aRecordingThatEndsByItselfSaysWhyOnce() async {
        await b.watching()
        await b.stream(#""recording":9"#)
        b.e.answer("stopRecording", done)
        await b.stream(#""say":"The recording stopped: the device is full.""#)
        #expect(m.note == "The recording stopped: the device is full. Recording saved in Photos.")
        await m.poll()
        #expect(b.e.calls("stopRecording").count == 1)
    }

    @Test func whatPhotosDoesNotTakeIsSaid() async {
        b.why = "The device is full."
        await b.watching()
        await b.stream(#""recording":9"#)
        b.e.answer("stopRecording", done)
        await m.toggleRecording()
        #expect(m.note == "The recording is not in Photos yet: The device is full. TapKVM tries again at its next start.")
    }

    @Test func theTimeOfARecording() {
        #expect([7, 754, 3723].map(clock) == ["0:07", "12:34", "1:02:03"])
    }
}

@MainActor
struct AdminPageTests {
    let b = Bench()
    var m: AppModel { b.m }
    private let rack = Page(address: "192.0.2.5:443", name: "rack")

    private func options() async {
        await m.poll()
        await m.pageOptions(m.boxes[0])
    }

    @Test func thePageOpensAfterTheCode() async {
        await options()
        #expect(m.pages[rack.address] == .success(PageStatus(remote: false, tunnel: true, canOpen: true, canChange: true)))
        b.e.answer("adminPageOpen", #"{"confirm":"code"}"#)
        await m.openPage(rack)
        guard case .confirm(let c) = m.sheet else { return #expect(Bool(false), "no question") }
        #expect(c.code && c.from == rack)
        b.e.answer("adminPageOpen", #"{"link":"http://127.0.0.1:4000/"}"#)
        await m.confirmPage("123456")
        #expect(b.e.calls("adminPageOpen").last == "adminPageOpen address=192.0.2.5:443 answer=123456 kind=code")
        #expect(m.pageLink == "http://127.0.0.1:4000/" && m.sheet == nil)
        await m.back()
        #expect(m.pageLink == nil && b.e.calls("adminPageClose").count == 1)
    }

    @Test func theSwitchShowsWhatTheBoxSays() async {
        await options()
        b.e.answer("adminPageRemote", #"{"remote":true}"#)
        await m.setPageRemote(rack, true)
        #expect(b.e.calls("adminPageRemote") == ["adminPageRemote address=192.0.2.5:443 answer= kind= on=true"])
        #expect(m.note == "The admin page over the internet is on.")
        guard case .success(let s) = m.pages[rack.address] else { return #expect(Bool(false), "no status") }
        #expect(s.remote)
    }

    @Test func anErrorStaysInTheOptions() async {
        await options()
        b.e.answer("adminPageOpen", #"{"error":"The box did not answer."}"#)
        await m.openPage(rack)
        #expect(m.sheet == .page(Page(address: rack.address, name: "rack", error: "The box did not answer.")))
        #expect(m.pageBusy == nil)
    }
}
