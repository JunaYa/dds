import XCTest
final class TabChecks: XCTestCase {
    func testBackupExport() {
        let app = XCUIApplication(bundleIdentifier: "com.dds.app")
        app.launch()
        let profile = app.webViews.buttons.matching(NSPredicate(format: "label IN %@", ["Profile", "我的"])).firstMatch
        XCTAssertTrue(profile.waitForExistence(timeout: 20))
        profile.tap()
        let export = app.webViews.buttons.matching(NSPredicate(format: "label IN %@", ["Export backup", "导出备份"])).firstMatch
        XCTAssertTrue(export.waitForExistence(timeout: 5))
        if !export.isHittable { app.webViews.firstMatch.swipeUp() }
        export.tap()
        let save = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@ OR label CONTAINS %@", "Save to Files", "存储到")).firstMatch
        XCTAssertTrue(save.waitForExistence(timeout: 10))
        let screenshot = XCTAttachment(screenshot: app.screenshot())
        screenshot.name = "Backup export sheet"
        screenshot.lifetime = .keepAlways
        add(screenshot)
        app.terminate()
    }

    func testAddRecordAction() {
        let app = XCUIApplication(bundleIdentifier: "com.dds.app")
        app.launch()
        let add = app.buttons["little-days.add-record"]
        XCTAssertTrue(add.waitForExistence(timeout: 20))
        let mine = app.buttons["little-days.tab.Analysis"]
        mine.tap()
        XCTAssertEqual(add.frame.midY, mine.frame.midY, accuracy: 8)
        XCTAssertGreaterThan(add.frame.minX, mine.frame.maxX)
        XCTAssertFalse(app.buttons["little-days.tab.My"].exists)
        let player = app.buttons["little-days.mini-player"]
        XCTAssertTrue(player.exists)
        XCTAssertLessThan(player.frame.maxY, mine.frame.minY)
        let bar = XCTAttachment(screenshot: app.screenshot())
        bar.name = "Trailing add action"
        bar.lifetime = .keepAlways
        self.add(bar)
        add.tap()
        let chooserTitle = app.webViews.staticTexts.matching(NSPredicate(
            format: "label IN %@", ["Capture a little moment", "记下一个小瞬间"]
        )).firstMatch
        XCTAssertTrue(chooserTitle.waitForExistence(timeout: 5))
        XCTAssertFalse(add.isHittable)
        let chooser = XCTAttachment(screenshot: app.screenshot())
        chooser.name = "Record type chooser"
        chooser.lifetime = .keepAlways
        self.add(chooser)
        let diaper = app.webViews.buttons.matching(NSPredicate(format: "label IN %@", ["Diaper", "尿布"])).firstMatch
        diaper.tap()
        let cancel = app.webViews.buttons.matching(NSPredicate(format: "label IN %@", ["Cancel", "取消"])).firstMatch
        XCTAssertTrue(cancel.waitForExistence(timeout: 5))
        cancel.tap()
        XCTAssertTrue(add.waitForExistence(timeout: 5))
        XCTAssertTrue(mine.isSelected)
        add.tap()
        XCTAssertTrue(chooserTitle.waitForExistence(timeout: 5))
        cancel.tap()
        XCTAssertTrue(add.waitForExistence(timeout: 5))
        XCTAssertTrue(mine.isSelected)
    }

    func testNativeTabs() {
        let app = XCUIApplication(bundleIdentifier: "com.dds.app")
        app.launchEnvironment["DDS_UI_TEST_LONG_PAGE"] = "1"
        app.launch()
        let home = app.buttons["little-days.tab.Records"]
        XCTAssertTrue(home.waitForExistence(timeout: 20), app.debugDescription)
        let analysis = app.buttons["little-days.tab.Analysis"]
        analysis.tap()
        XCTAssertTrue(analysis.isSelected)
        let profile = app.webViews.buttons.matching(NSPredicate(format: "label IN %@", ["Profile", "我的"])).firstMatch
        profile.tap()
        XCTAssertFalse(analysis.isHittable)
        let back = app.webViews.buttons.matching(NSPredicate(format: "label IN %@", ["Back", "返回"])).firstMatch
        XCTAssertTrue(back.waitForExistence(timeout: 5))
        let profilePage = XCTAttachment(screenshot: app.screenshot())
        profilePage.name = "Profile page"
        profilePage.lifetime = .keepAlways
        add(profilePage)
        back.tap()
        XCTAssertTrue(analysis.waitForExistence(timeout: 5))
        XCTAssertTrue(analysis.isSelected)
        home.tap()
        XCTAssertTrue(home.isSelected)
        let player = app.buttons["little-days.mini-player"]
        XCTAssertTrue(player.exists)
        let before = XCTAttachment(screenshot: app.screenshot())
        before.name = "Expanded"
        before.lifetime = .keepAlways
        add(before)
        app.webViews.firstMatch.swipeUp()
        sleep(2)
        let after = XCTAttachment(screenshot: app.screenshot())
        after.name = "After scrolling down"
        after.lifetime = .keepAlways
        add(after)
        XCTAssertTrue(app.tabBars.buttons.matching(NSPredicate(format: "value CONTAINS 'Collapsed'")).firstMatch.exists, app.debugDescription)
        // Inline with the collapsed bar, which hides the add action's identifier.
        XCTAssertTrue(player.isHittable)
        app.webViews.firstMatch.swipeDown()
        sleep(2)
        // A swipe may not reach the top on taller screens; tapping the collapsed tab expands it.
        if !home.exists { app.tabBars.buttons.firstMatch.tap() }
        XCTAssertTrue(home.waitForExistence(timeout: 5))
        XCTAssertTrue(home.isSelected)
    }
}
