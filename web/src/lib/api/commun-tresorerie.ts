// Briques communes des modules d'API de la trésorerie, des relevés, des prélèvements et du
// rapprochement (`tresorerie.ts`, `releves.ts`, `prelevements.ts`, `rapprochement.ts`) : gardes de
// champs et construction sûre des chemins. Le serveur décide de tout ; ces gardes ne contrôlent que
// la forme de ce qu'il rend (montants signés en chaînes décimales exactes, jamais de `number`).

import { estDateIso } from '../dates.ts';
import { estCanoniqueSigne } from '../montants.ts';
import { curseurOuNul, entier, estId, estObjet } from './gardes.ts';
import { lireUuid, type Uuid } from './types.ts';

export { curseurOuNul, entier, estId, estObjet };

export const estDate = (v: unknown): v is string => typeof v === 'string' && estDateIso(v);
export const estDateNulle = (v: unknown): v is string | null => v === null || estDate(v);

/** Instant RFC 3339 rendu par le serveur (`2026-11-19T08:00:00.000000Z`), forme seulement. */
export const estInstant = (v: unknown): v is string =>
	typeof v === 'string' && /^\d{4}-\d{2}-\d{2}T[0-9:.]{8,16}(Z|[+-]\d{2}:\d{2})$/.test(v);

/** Texte libre d'affichage (libellé, nom) : borné, à afficher comme texte seulement. */
export const estTexte = (v: unknown): v is string => typeof v === 'string' && v.length <= 4000;
export const estTexteNul = (v: unknown): v is string | null => v === null || estTexte(v);

/** Montant signé canonique (`-1500.5`) rendu par le serveur. */
export const estSigne = estCanoniqueSigne;
export const estSigneNul = (v: unknown): v is string | null => v === null || estSigne(v);

/** Code stable du serveur (motif, avertissement, statut) : minuscules, chiffres et `_`. */
export const estCode = (v: unknown): v is string =>
	typeof v === 'string' && /^[a-z0-9_]{1,64}$/.test(v);

export const estIdNul = (v: unknown): v is string | null => v === null || estId(v);

/** Numéro de compte rendu par le serveur (chiffres, éventuellement `-NN`). */
export const estNumero = (v: unknown): v is string =>
	typeof v === 'string' && /^[0-9A-Za-z-]{1,40}$/.test(v);

export interface RefCompte {
	id: Uuid;
	numero: string;
}

export const estRefCompte = (v: unknown): v is RefCompte =>
	estObjet(v) && estId(v.id) && estNumero(v.numero);

/** Identifiant d'un chemin : un UUID strict, sinon `TypeError` (jamais de segment libre). */
export function identifiant(valeur: string): Uuid {
	const id = lireUuid(valeur);
	if (id === null) throw new TypeError('identifiant invalide');
	return id;
}

/** `?a=1&b=2` ou chaîne vide ; les valeurs sont encodées. */
export function requete(
	paires: readonly (readonly [string, string | number | undefined])[]
): string {
	const p = new URLSearchParams();
	for (const [cle, valeur] of paires) if (valeur !== undefined) p.set(cle, String(valeur));
	const texte = p.toString();
	return texte === '' ? '' : `?${texte}`;
}

export const racine = (cabinet: Uuid, dossier: Uuid): string =>
	`/api/cabinets/${cabinet}/dossiers/${dossier}`;
