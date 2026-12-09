import { defineConfig, loadEnv } from "vite";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig(({ mode }) => {
  const { VITE_DOWNLOAD_URL: downloadUrl } = loadEnv(mode, process.cwd());
  const url = downloadUrl ? new URL(downloadUrl) : null;
  if (url && (url.protocol !== "https:" || url.username || url.password)) {
    throw new Error("VITE_DOWNLOAD_URL must be an HTTPS URL without credentials.");
  }
  const href = url?.href.replaceAll("&", "&amp;").replaceAll('"', "&quot;");
  return {
    base: "./",
    plugins: [tailwindcss(), {
      name: "little-days-download-link",
      transformIndexHtml(html) {
        return html
          .replace("<!-- download:nav -->", href ? '<a href="#download">下载</a>' : "")
          .replace("<!-- download:section -->", href
            ? `<section class="downloads wrap" id="download"><h2>下载 Little Days</h2><a class="cta" href="${href}">查看发行版本</a></section>`
            : "");
      },
    }],
  };
});
