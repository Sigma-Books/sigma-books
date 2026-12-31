// Crochets de chargement des tests de rendu (`node --test`, sans dépendance de plus) : un fichier
// `.svelte` est compilé pour le serveur (rendu en chaîne, avec `svelte/server`) et les modules
// `$app/*` de SvelteKit sont remplacés par de petits substituts. Réservé aux tests.

import { readFile } from 'node:fs/promises';
import type { LoadHook, ResolveHook } from 'node:module';
import { fileURLToPath } from 'node:url';
import { compile } from 'svelte/compiler';

const SUBSTITUTS = new Map<string, string>([
	['$app/navigation', new URL('./app-navigation.ts', import.meta.url).href],
	['$app/paths', new URL('./app-paths.ts', import.meta.url).href],
	// Module à runes (état de la boîte de ré-authentification) : substitut sans état pour le rendu.
	['#lib/reauthentification.svelte.ts', new URL('./reauthentification.ts', import.meta.url).href]
]);

export const resolve: ResolveHook = async (specifier, contexte, suite) => {
	const substitut = SUBSTITUTS.get(specifier);
	if (substitut !== undefined) return { url: substitut, shortCircuit: true };
	return suite(specifier, contexte);
};

export const load: LoadHook = async (url, contexte, suite) => {
	if (!url.endsWith('.svelte')) return suite(url, contexte);
	const source = await readFile(new URL(url), 'utf8');
	const { js } = compile(source, {
		filename: fileURLToPath(url),
		generate: 'server',
		runes: true
	});
	return { format: 'module', source: js.code, shortCircuit: true };
};
