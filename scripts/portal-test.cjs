// Offline browser regression checks. Run after scripts/build_portal.py.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const { execFileSync } = require("node:child_process");
const { chromium } = require("playwright");
const root = path.resolve(__dirname, "..");
const target = path.join(root, "target");
const portal = process.argv[2] || path.join(target, "portal-0.4");

async function test(browser) {
  const page = await browser.newPage({ viewport: {width:1400, height:900}, colorScheme: "light" });
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  page.on("console", m => { if (m.type() === "error") errors.push(m.text()); });
  page.on("request", r => { if (!r.url().startsWith("file:")) errors.push(r.url()); });
  const go = file => page.goto(pathToFileURL(path.join(portal, file)).href);
  const text = selector => page.locator(selector).textContent();
  await go("index.html");
  await page.locator("[data-pane=checklist] input").nth(1).check();
  assert.equal(await text("[data-pane=checklist] output"), "2 / 3");
  await page.click("[data-pane=checklist] .reset");
  assert.equal(await text("[data-pane=checklist] output"), "1 / 3");
  await page.click("[data-show=hello]");
  await page.click(".add");
  assert.equal(await text("[data-pane=hello] output"), "1");
  await page.click("[data-show=settings]");
  await page.focus("input[type=range]");
  await page.keyboard.press("ArrowRight");
  assert.equal(await text("[data-pane=settings] output"), "5%");
  await page.keyboard.press("Control+k");
  await page.fill("#query","ui.button");
  assert.equal(await page.getAttribute(".chosen","href"), "ref-widgets-WidgetExt.html#method-button");
  await page.fill("#query","on_value_change");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("Enter");
  await page.waitForURL("**/ref-widgets-Slider.html#method-on_value_change");
  await page.click("[data-lang]");
  await page.waitForURL("**/en-ref-widgets-Slider.html#method-on_value_change");
  await page.keyboard.press("/");
  await page.fill("#query","meneau::widgets::Slider");
  assert.equal(await page.getAttribute(".chosen","href"),"en-ref-widgets-Slider.html");
  await page.keyboard.press("Escape");
  assert.equal(await page.isVisible("dialog"), false);
  await page.click("[data-theme]");
  assert.equal(await page.getAttribute("html","data-scheme"), "dark");
  await go("first.html");
  await page.click('.quiz [data-answer="0"]');
  assert.match(await text(".quiz p"),/^再想想/);
  await page.click('.quiz [data-answer="1"]');
  assert.match(await text(".quiz p"),/^答对了/);
  await go("ref-widgets-WidgetExt.html");
  const declaration = await text(".signature code");
  assert.match(declaration,/\n    fn button/);
  assert.doesNotMatch(declaration,/Show \d+ methods/);
  for (const [id, tier] of [["widgets-Button","stable"], ["kernel-Kernel","advanced"], ["desktop-ipc-Client","experimental"]]) {
    await go("ref-"+id+".html");
    assert(await page.isVisible(".api-policy .api-level."+tier));
    await page.click(".api-policy");
    await page.waitForURL("**/stability.html");
  }
  await page.click("[data-lang]");
  await page.waitForURL("**/en-stability.html");
  assert.match(await text("#main"), /E0283/);
  await go("control-rich_text.html");
  assert.equal(await page.locator(".code code").first().textContent(), 'ui.text("Hello, ").accent("Meneau!").title().build()');
  await page.click('.control-detail a[href="rich.html"]');
  await page.waitForURL("**/rich.html");
  assert.match(await text("#main"),/\.accent\("Meneau!"\)/);
  assert.match(await text("#main"),/rich!\(/);
  await page.click("[data-lang]");
  await page.waitForURL("**/en-rich.html");
  assert.match(await text("#main"),/\.markdown\(/);
  await go("catalog.html");
  assert.equal(await page.locator(".control-group").count(),6);
  assert.equal(await page.locator(".control-card").count(),43);
  assert.equal(await page.locator(".control-card img").count(),86);
  assert(await page.locator(".control-card img").evaluateAll(images => images.every(
    img => img.complete && img.naturalWidth === 288 && img.naturalHeight === 154)));
  for (const mode of ["dark","light"]) {
    if (await page.getAttribute("html","data-scheme") !== mode) await page.click("[data-theme]");
    assert.equal(await page.locator(".control-card .preview-"+mode+":visible").count(),43);
  }
  await page.click("[data-group=layout]");
  assert.equal(await page.locator(".control-card:visible").count(),7);
  await page.fill("#control-query","网格");
  assert.equal(await page.locator(".control-card:visible").count(),1);
  await page.fill("#control-query","missing-widget");
  await page.click(".control-empty button");
  assert.equal(await page.locator(".control-card:visible").count(),43);
  await page.fill("#control-query","ui.slider");
  await page.keyboard.press("Enter");
  await page.waitForURL("**/control-slider.html");
  assert.match(await page.locator(".code code").first().textContent(),/\.slider\(/);
  await page.click("[data-lang]");
  await page.waitForURL("**/en-control-slider.html");
  await go("catalog.html");
  await page.click('.control-card[href="control-button.html"]');
  await page.click('a[href="controls-guide.html#s2"]');
  await page.waitForURL("**/controls-guide.html#s2");
  assert.equal(await page.locator("td a").count(),43);
  await page.click(".try-button");
  assert.equal(await text(".lab-stage output"),"1");
  await page.check("[name=full]");
  const project = path.join(target,"portal-lab-check");
  fs.mkdirSync(path.join(project,"src/bin"),{recursive:true});
  for (const file of ["Cargo.toml","Cargo.lock"]) {
    fs.copyFileSync(path.join(target,"portal-consumer",file),path.join(project,file));
  }
  for (const variant of ["primary","standard","ghost"]) {
    await page.selectOption("[name=variant]",{label:variant});
    if (variant === "standard") {
      await page.uncheck("[name=pill]");
      await page.uncheck("[name=icon]");
      await page.selectOption("[name=height]",{label:"48"});
    }
    if (variant === "ghost") {
      await page.check("[name=disabled]");
      assert(await page.isDisabled(".try-button"));
    }
    const code = await text("[data-lab] code");
    assert.match(code,/fn main\(\)/);
    if (variant === "standard") assert.match(code,/\.height\(48\)/);
    if (variant === "ghost") assert.match(code,/\.disabled\(true\)/);
    fs.writeFileSync(path.join(project,"src/bin",variant==="primary"?"hello.rs":variant+".rs"),code);
  }
  await page.click("[data-lab] .restore");
  assert.equal(await text(".lab-stage output"), "0");
  assert.equal(await page.isDisabled(".try-button"), false);
  for (const width of [320,390,768,920,1024,1400]) {
    await page.setViewportSize({width,height:840});
    for (const file of ["index","first","catalog","control-button","rich","control-markdown","stability","api-widgets","control-virtual_list","examples","api","ref-desktop-DesktopProgram","example-gpu_studio","performance"]) {
      for (const locale of ["","en-"]) {
        await go(locale+file+".html");
        assert(await page.evaluate(() => document.documentElement.scrollWidth<=innerWidth),locale+file+" @ "+width);
        assert.equal(await page.locator("h1").count(),1);
      }
    }
  }
  await page.setViewportSize({width:390,height:840});
  await page.click("[data-menu]");
  assert(await page.isVisible(".mobile"));
  await page.click('.mobile a[href="en-catalog.html"]');
  await page.waitForURL("**/en-catalog.html");
  await page.click('.control-gallery footer a[href="en-controls-guide.html"]');
  await page.click(".chapters");
  assert(await page.isVisible(".sidebar"));
  await page.keyboard.press("Escape");
  assert.equal(await page.isVisible(".sidebar"),false);
  assert.deepEqual(errors,[]);
  execFileSync("cargo",["check","--locked","--offline","--manifest-path",path.join(project,"Cargo.toml"),"--bins"],
    {cwd:root,stdio:"inherit"});
  console.log("Offline navigation, keyboard search, quizzes, demos, 168 layout cases and 3 generated Rust programs passed.");
}

(async()=>{
  const browser = await chromium.launch({headless:true});
  try { await test(browser); } finally { await browser.close(); }
})().catch(e=>{console.error(e); process.exitCode=1;});
