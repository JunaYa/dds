import { defineConfig, loadEnv } from "vite";
import tailwindcss from "@tailwindcss/vite";
import { fileURLToPath } from "node:url";

export default defineConfig(({ mode }) => {
  const { VITE_DOWNLOAD_URL: downloadUrl, VITE_SUPPORT_EMAIL: supportEmail } = loadEnv(mode, process.cwd());
  const url = downloadUrl ? new URL(downloadUrl) : null;
  if (url && (url.protocol !== "https:" || url.username || url.password)) {
    throw new Error("VITE_DOWNLOAD_URL must be an HTTPS URL without credentials.");
  }
  if (supportEmail && !/^[a-z0-9._+%-]+@[a-z0-9-]+(?:\.[a-z0-9-]+)+$/i.test(supportEmail)) {
    throw new Error("VITE_SUPPORT_EMAIL must be a public support email address.");
  }
  const href = url?.href.replaceAll("&", "&amp;").replaceAll('"', "&quot;");
  return {
    base: "./",
    build: {
      rolldownOptions: {
        input: {
          home: fileURLToPath(new URL("./index.html", import.meta.url)),
          privacy: fileURLToPath(new URL("./privacy.html", import.meta.url)),
          support: fileURLToPath(new URL("./support.html", import.meta.url)),
        },
      },
    },
    plugins: [tailwindcss(), {
      name: "little-days-download-link",
      transformIndexHtml(html) {
        return html
          .replace("<!-- download:nav -->", href ? '<a href="#download">下载</a>' : "")
          .replace("<!-- download:section -->", href
            ? `<section class="downloads wrap" id="download"><h2>下载 Little Days</h2><a class="cta" href="${href}">查看发行版本</a></section>`
            : "")
          .replace("<!-- support:contact -->", supportEmail
            ? `<p><a href="mailto:${supportEmail}">${supportEmail}</a></p>`
            : "");
      },
    }],
  };
});
