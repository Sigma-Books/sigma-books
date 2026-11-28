// Aides d'affichage du lettrage manuel : sélection de lignes, écart indicatif, filtre des lignes
// ouvertes, fusion des pages. Aucune règle comptable : le serveur décide de l'admissibilité d'un
// lettrage, de l'imputation et des résiduels ; l'écart ci-dessous n'est qu'un repère de lecture,
// calculé sur les chaînes décimales du serveur en entiers `BigInt` (jamais de `number`).

import type { CompteLettrage, LigneLettrable, Lettrage, RefLigne } from './api/lettrage.ts';
import { depuisUnites, estNul, versUnites } from './montants.ts';

/** Lignes par page de lecture : le serveur borne la page, la suite se demande par curseur. */
export const LIGNES_PAR_PAGE = 200;

/** Clé stable d'une ligne : écriture validée et position (la même que celle du serveur). */
export function cleLigne(l: Pick<LigneLettrable, 'ecriture' | 'position'>): string {
	return `${l.ecriture}:${l.position}`;
}

/** Sélection après un clic (ou une barre d'espace) sur une ligne : nouvelle valeur, l'ancienne reste intacte. */
export function basculer(selection: ReadonlySet<string>, cle: string): Set<string> {
	const suivante = new Set(selection);
	if (!suivante.delete(cle)) suivante.add(cle);
	return suivante;
}

/** Sélectionne ou désélectionne un ensemble de lignes (« tout sélectionner » d'un compte). */
export function baculerTout(
	selection: ReadonlySet<string>,
	cles: readonly string[],
	selectionner: boolean
): Set<string> {
	const suivante = new Set(selection);
	for (const c of cles) {
		if (selectionner) suivante.add(c);
		else suivante.delete(c);
	}
	return suivante;
}

/** Lignes cochées, dans l'ordre de l'affichage, pour former le corps de la demande. */
export function lignesChoisies(
	lignes: readonly LigneLettrable[],
	selection: ReadonlySet<string>
): LigneLettrable[] {
	return lignes.filter((l) => selection.has(cleLigne(l)));
}

export function refsDe(lignes: readonly LigneLettrable[]): RefLigne[] {
	return lignes.map((l) => ({ ecriture: l.ecriture, position: l.position }));
}

/** Une ligne est ouverte tant que son résiduel (calculé par le serveur) n'est pas nul. */
export function estOuverte(l: Pick<LigneLettrable, 'residuel'>): boolean {
	return !estNul(l.residuel);
}

export function lignesAffichees(
	lignes: readonly LigneLettrable[],
	avecSoldees: boolean
): LigneLettrable[] {
	return avecSoldees ? [...lignes] : lignes.filter(estOuverte);
}

export type CoteEcart = 'aucun' | 'debit' | 'credit';

export interface EcartIndicatif {
	/** Somme des résiduels des lignes choisies au débit. */
	debit: string;
	/** Somme des résiduels des lignes choisies au crédit. */
	credit: string;
	/** Valeur absolue de la différence. */
	difference: string;
	/** Côté qui dépasse l'autre : cette part restera ouverte (le serveur impute et recalcule). */
	cote: CoteEcart;
}

/**
 * Écart **indicatif** de la sélection, sur les résiduels. Le serveur impute le plus petit des deux
 * côtés et recalcule les résiduels : il fait foi, y compris sur les refus.
 */
export function ecartSelection(choisies: readonly LigneLettrable[]): EcartIndicatif {
	let d = 0n;
	let c = 0n;
	for (const l of choisies) {
		if (l.sens === 'debit') d += versUnites(l.residuel);
		else c += versUnites(l.residuel);
	}
	const diff = d - c;
	return {
		debit: depuisUnites(d),
		credit: depuisUnites(c),
		difference: depuisUnites(diff < 0n ? -diff : diff),
		cote: diff === 0n ? 'aucun' : diff > 0n ? 'debit' : 'credit'
	};
}

/** Au moins une ligne de chaque sens parmi les lignes choisies (aide à l'activation du bouton). */
export function aDeuxCotes(choisies: readonly LigneLettrable[]): boolean {
	return choisies.some((l) => l.sens === 'debit') && choisies.some((l) => l.sens === 'credit');
}

/**
 * Ajoute une page de lecture aux comptes déjà lus : lignes et lettrages d'un même compte sont
 * regroupés, sans doublon (un lettrage cité par deux pages n'apparaît qu'une fois ; la page la
 * plus récente l'emporte, elle est relue après).
 */
export function fusionnerPages(
	deja: readonly CompteLettrage[],
	page: readonly CompteLettrage[]
): CompteLettrage[] {
	const par = new Map<string, CompteLettrage>();
	for (const c of deja) {
		par.set(c.compte.id, { ...c, lignes: [...c.lignes], lettrages: [...c.lettrages] });
	}
	for (const c of page) {
		const present = par.get(c.compte.id);
		if (present === undefined) {
			par.set(c.compte.id, { ...c, lignes: [...c.lignes], lettrages: [...c.lettrages] });
			continue;
		}
		const cles = new Set(present.lignes.map(cleLigne));
		present.lignes.push(...c.lignes.filter((l) => !cles.has(cleLigne(l))));
		for (const lettrage of c.lettrages) {
			const i = present.lettrages.findIndex((x) => x.id === lettrage.id);
			if (i < 0) present.lettrages.push(lettrage);
			else present.lettrages[i] = lettrage;
		}
	}
	return [...par.values()];
}

/** Lettrages non rompus d'abord (leur dé-lettrage reste possible), les rompus ensuite, à titre d'historique. */
export function lettragesTries(lettrages: readonly Lettrage[]): Lettrage[] {
	return [...lettrages].sort((a, b) => {
		const ra = a.rupture === null || a.rupture === undefined ? 0 : 1;
		const rb = b.rupture === null || b.rupture === undefined ? 0 : 1;
		return ra - rb || (a.date < b.date ? 1 : a.date > b.date ? -1 : 0);
	});
}

/**
 * Retire de la sélection les lignes que la lecture ne montre plus (après un lettrage, les lignes
 * soldées disparaissent de la vue des lignes ouvertes).
 */
export function selectionRestante(
	selection: ReadonlySet<string>,
	lignes: readonly LigneLettrable[]
): Set<string> {
	const presentes = new Set(lignes.map(cleLigne));
	return new Set([...selection].filter((c) => presentes.has(c)));
}

/**
 * Écritures qui ont au moins une ligne ouverte (identifiants distincts, dans l'ordre de lecture) et
 * numéros de toutes les écritures lues : le serveur ne rend pas le numéro avec les échéances.
 */
export function ecrituresOuvertes(lignes: readonly LigneLettrable[]): {
	ids: string[];
	numeros: Map<string, string>;
} {
	const ids: string[] = [];
	const numeros = new Map<string, string>();
	for (const l of lignes) {
		numeros.set(l.ecriture, l.numero);
		if (estOuverte(l) && !ids.includes(l.ecriture)) ids.push(l.ecriture);
	}
	return { ids, numeros };
}
