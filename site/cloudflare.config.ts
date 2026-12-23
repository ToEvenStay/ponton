import { defineConfig } from "cf/config";

// Page de Ponton : des fichiers statiques, aucun code serveur.
export default defineConfig({
	worker: {
		name: "ponton",
		compatibilityDate: "2026-12-16",
		assets: { notFoundHandling: "404-page" },
		domains: ["ponton.toevenstay.com"],
	},
});
