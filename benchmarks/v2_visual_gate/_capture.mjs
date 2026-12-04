
import { chromium } from 'playwright';
const url = 'http://127.0.0.1:61719';
const browser = await chromium.launch();
const context = await browser.newContext({
  viewport: { width: 1440, height: 900 },
  deviceScaleFactor: 2,
  colorScheme: 'dark',
});
const page = await context.newPage();
await page.goto(url, { waitUntil: 'networkidle' });
await page.waitForTimeout(800);

// 1. Dark Tahoe Glass — default view (active conversation or workbench)
await page.screenshot({ path: '/Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v2_visual_gate/v2_desktop_dark_main.png.tmp', type: 'png' });

// Open right inspector if closed (click toggle button or press Meta+J)
const inspectorOpen = await page.locator('.inspector-drawer, [data-testid="inspector-drawer"]').count();
if (inspectorOpen === 0) {
  await page.keyboard.press('Meta+j');
  await page.waitForTimeout(400);
}
await page.screenshot({ path: '/Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v2_visual_gate/v2_desktop_dark_inspector.png.tmp', type: 'png' });

// Click Builtin Preview tab if visible
const previewTab = page.getByRole('tab', { name: /内置预览|Preview/i }).first();
if (await previewTab.count()) {
  await previewTab.click();
  await page.waitForTimeout(400);
  await page.screenshot({ path: '/Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v2_visual_gate/v2_desktop_dark_preview_tab.png.tmp', type: 'png' });
}

// Click Settings button
const settingsBtn = page.getByRole('button', { name: /设置|Settings/i }).first();
if (await settingsBtn.count()) {
  await settingsBtn.click();
  await page.waitForTimeout(450);
  await page.screenshot({ path: '/Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v2_visual_gate/v2_desktop_settings_appearance.png.tmp', type: 'png' });

  // Switch to Paper Light preset or Light mode inside settings
  const lightBtn = page.getByRole('button', { name: /浅色|Light/i }).first();
  if (await lightBtn.count()) {
    await lightBtn.click();
    await page.waitForTimeout(350);
  }
  const closeBtn = page.getByRole('button', { name: /关闭|Close|×/i }).first();
  if (await closeBtn.count()) {
    await closeBtn.click();
    await page.waitForTimeout(350);
  } else {
    await page.keyboard.press('Escape');
    await page.waitForTimeout(350);
  }
  await page.screenshot({ path: '/Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v2_visual_gate/v2_desktop_light_workbench.png.tmp', type: 'png' });
}

// Click New Thread to inspect Empty Focal State
const newBtn = page.getByRole('button', { name: /新对话|New Thread|新建/i }).first();
if (await newBtn.count()) {
  await newBtn.click();
  await page.waitForTimeout(400);
  await page.screenshot({ path: '/Users/vincentadamnemessis/.t3/projects/nexus/benchmarks/v2_visual_gate/v2_desktop_light_empty.png.tmp', type: 'png' });
}

await browser.close();
console.log('PLAYWRIGHT_OK');
