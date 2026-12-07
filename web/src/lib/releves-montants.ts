// Lecture d'un montant **signé** saisi dans le format du dossier (`-1 500,50`), pour les bornes des
// règles : le signe est une entrée ou une sortie d'argent, le serveur reste seul juge du montant.

import { diagnostiquerMontant, lireCanoniqueSigne, type LectureMontant } from './montants.ts';
import type { Regional } from './regional.ts';

export function diagnostiquerMontantSigne(saisie: string, r: Regional): LectureMontant {
	const t = saisie.trim();
	const negatif = t.startsWith('-') || t.startsWith('−');
	const lu = diagnostiquerMontant(negatif ? t.slice(1) : t, r);
	if (!lu.ok) return lu;
	const signe = negatif && lu.montant !== '0' ? `-${lu.montant}` : lu.montant;
	return lireCanoniqueSigne(signe) === null
		? { ok: false, motif: 'illisible' }
		: { ok: true, montant: signe };
}
