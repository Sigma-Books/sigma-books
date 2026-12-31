import assert from 'node:assert/strict';
import { test } from 'node:test';
import { PLAGES_INTERDITES, pointInterdit, texteSur, longueurOctets } from './texte.ts';

test('la longueur est comptée en octets UTF-8, pas en unités UTF-16', () => {
	assert.equal(longueurOctets('abc'), 3);
	assert.equal(longueurOctets('é'.repeat(300)), 600);
	assert.equal('é'.repeat(300).length, 300);
	assert.equal(longueurOctets('€'), 3);
	assert.equal(longueurOctets('😀'), 4);
	assert.ok(longueurOctets('é'.repeat(300)) > 400);
});

test('texte sûr : chaque caractère refusé par le serveur est refusé, aux bornes de chaque plage', () => {
	for (const [debut, fin] of PLAGES_INTERDITES) {
		for (const point of [debut, fin, Math.floor((debut + fin) / 2)]) {
			assert.equal(texteSur(`a${String.fromCodePoint(point)}b`), false, point.toString(16));
		}
		// Les voisins immédiats hors plage ne sont refusés que s'ils sont dans une autre plage.
		for (const voisin of [debut - 1, fin + 1]) {
			const dansUneAutre = PLAGES_INTERDITES.some(([d, f]) => voisin >= d && voisin <= f);
			assert.equal(pointInterdit(voisin), dansUneAutre, voisin.toString(16));
		}
	}
	// Exemples nommés par le serveur (test `caracteres_interdits`).
	for (const c of [
		'\u0007',
		'\n',
		'\u202E',
		'\u200B',
		'\uFEFF',
		'\u2028',
		'\u2029',
		'\u00AD',
		'\u0085'
	]) {
		assert.equal(texteSur(c), false, c.codePointAt(0)?.toString(16));
	}
	assert.equal(texteSur(String.fromCodePoint(0xe0041)), false);
	for (const c of ['a', 'é', ' ', '°', '€', '\u00A0', 'ض', '😀'])
		assert.equal(texteSur(c), true, c);
	assert.equal(texteSur('Facture n°1'), true);
});

test('texte sûr : le tableau est exactement celui de la source Rust (caractere_interdit)', async () => {
	const { existsSync } = await import('node:fs');
	const { readFile } = await import('node:fs/promises');
	const chemin = new URL('../../../../crates/api/src/pieces/mod.rs', import.meta.url);
	// Le test compare à la source du dépôt ; hors dépôt complet (sources absentes), il n'a rien à comparer.
	if (!existsSync(chemin)) return;
	const source = await readFile(chemin, 'utf8');
	const debut = source.indexOf('pub fn caractere_interdit');
	const bloc = source.slice(debut, source.indexOf("/// Texte d'une pièce admis", debut));
	const rust: [number, number][] = [];
	for (const m of bloc.matchAll(/'\\u\{([0-9A-Fa-f]+)\}'(?:\.\.='\\u\{([0-9A-Fa-f]+)\}')?/g)) {
		const a = parseInt(m[1], 16);
		rust.push([a, m[2] === undefined ? a : parseInt(m[2], 16)]);
	}
	assert.ok(rust.length > 20, 'plages Rust non trouvées');
	// `is_control()` (Cc) : U+0000..U+001F et U+007F..U+009F, ajoutés par le serveur hors du `matches!`.
	const attendu = [[0, 0x1f], [0x7f, 0x9f], ...rust].sort((x, y) => x[0] - y[0]);
	const present = [...PLAGES_INTERDITES].map((r) => [r[0], r[1]]).sort((x, y) => x[0] - y[0]);
	assert.deepEqual(present, attendu);
});
