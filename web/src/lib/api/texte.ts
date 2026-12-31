// Longueurs de texte comme le serveur les compte.

/** Longueur en octets UTF-8 : le serveur borne le motif d'une contre-passation en octets. */
export function longueurOctets(texte: string): number {
	return new TextEncoder().encode(texte).length;
}

/**
 * Plages de caractères refusées dans un texte de pièce (motif, nom, note) : **même définition que le
 * serveur** (`crates/api/src/pieces/mod.rs::caractere_interdit`, Unicode 16.0) : contrôles `Cc`,
 * formats `Cf` (dont les contrôles bidirectionnels comme U+202E, U+200B, U+00AD), séparateurs de ligne
 * et de paragraphe (U+2028, U+2029). Un test compare ce tableau à la source Rust.
 */
export const PLAGES_INTERDITES: readonly (readonly [number, number])[] = [
	[0x0000, 0x001f],
	[0x007f, 0x009f],
	[0x00ad, 0x00ad],
	[0x0600, 0x0605],
	[0x061c, 0x061c],
	[0x06dd, 0x06dd],
	[0x070f, 0x070f],
	[0x0890, 0x0891],
	[0x08e2, 0x08e2],
	[0x180e, 0x180e],
	[0x200b, 0x200f],
	[0x2028, 0x202e],
	[0x2060, 0x2064],
	[0x2066, 0x206f],
	[0xfeff, 0xfeff],
	[0xfff9, 0xfffb],
	[0x110bd, 0x110bd],
	[0x110cd, 0x110cd],
	[0x13430, 0x1343f],
	[0x1bca0, 0x1bca3],
	[0x1d173, 0x1d17a],
	[0xe0001, 0xe0001],
	[0xe0020, 0xe007f]
];

/** Vrai si le point de code est refusé par le serveur dans un texte de pièce. */
export function pointInterdit(point: number): boolean {
	return PLAGES_INTERDITES.some(([debut, fin]) => point >= debut && point <= fin);
}

/** Texte admis par le serveur : sans caractère de contrôle, de format ni séparateur de ligne. */
export function texteSur(texte: string): boolean {
	for (const c of texte) if (pointInterdit(c.codePointAt(0) ?? 0)) return false;
	return true;
}
