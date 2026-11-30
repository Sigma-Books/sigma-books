// Éditions de tiers : libellés, annuaire des tiers et fusion des pages lues une à une. Aucune
// logique comptable : tranches, résiduels, soldes et totaux viennent du serveur. Module pur, testé
// sous `node --test`.
//
// Ergonomie (chaque choix cite sa source, « choix Sigma » sinon) :
// - une ligne par tiers, une colonne par tranche, un total par colonne et un solde, comme la liste
//   de la balance âgée de Tryton (`tryton/modules/account/view/aged_balance_list.xml`, colonnes
//   `term0` à `term3`, `balance`, `sum="1"`) ;
// - les lignes ouvertes d'un tiers sont dépliables sur demande, comme l'option « détail des lignes »
//   d'OCA (`account_financial_report/wizard/aged_partner_balance_wizard.py:33`,
//   `show_move_line_details`) ;
// - débits et crédits restent séparés dans chaque tranche, sans compensation (ADR 0033 point 4,
//   choix Sigma A'1) ; ni Tryton ni OCA n'ont deux colonnes par tranche.

import type {
	AvertissementEditionTiers,
	BlocTiers,
	EditionTiers,
	NatureEditionTiers,
	StatutLigne,
	Tranche
} from './api/editions-tiers.ts';
import { chercher, traduire } from './i18n/index.ts';

/** Ce que l'interface sait des tiers et des comptes du dossier, pour nommer les identifiants. */
export interface Annuaire {
	tiers: ReadonlyMap<string, { code: string | null; nom: string }>;
	/** Numéro de compte vers intitulé. */
	comptes: ReadonlyMap<string, string>;
}

export function annuaireDe(
	tiers: readonly { id: string; nom: string; code?: string }[],
	comptes: readonly { numero: string; intitule: string }[]
): Annuaire {
	return {
		tiers: new Map(tiers.map((t) => [t.id, { code: t.code ?? null, nom: t.nom }])),
		comptes: new Map(comptes.map((c) => [c.numero, c.intitule]))
	};
}

export const libelleEditionTiers = (n: NatureEditionTiers): string =>
	traduire(`edition_tiers.nature.${n}`);

/** « code — nom » ; un tiers que la liste ne contient pas est cité par le début de son identifiant. */
export function libelleTiers(id: string, a: Annuaire): string {
	const t = a.tiers.get(id);
	if (t === undefined) return traduire('edition_tiers.tiers_inconnu', { ref: id.slice(0, 8) });
	return t.code === null || t.code === '' ? t.nom : `${t.code} — ${t.nom}`;
}

/** Code auxiliaire du tiers, ou vide. */
export const codeTiers = (id: string, a: Annuaire): string => a.tiers.get(id)?.code ?? '';
/** Nom du tiers, ou le libellé de repli. */
export const nomTiers = (id: string, a: Annuaire): string =>
	a.tiers.get(id)?.nom ?? traduire('edition_tiers.tiers_inconnu', { ref: id.slice(0, 8) });

/** « 411 — Clients » ; un compte inconnu est rendu par son numéro. */
export function libelleCompte(numero: string, a: Annuaire): string {
	const i = a.comptes.get(numero);
	return i === undefined ? numero : `${numero} — ${i}`;
}

/**
 * Titre d'une colonne de tranche. La dernière (`a` absent) est « plus de » la dernière borne
 * reçue : `bornes` est celle que le serveur a appliquée.
 */
export function libelleTranche(t: Tranche, bornes: readonly number[]): string {
	if (t.nature === 'non_echu') return traduire('edition_tiers.tranche.non_echu');
	if (t.a !== null && t.de !== null) {
		return traduire('edition_tiers.tranche.bornee', { de: t.de, a: t.a });
	}
	return traduire('edition_tiers.tranche.au_dela', { borne: bornes[bornes.length - 1] ?? 0 });
}

export const libelleStatutLigne = (s: StatutLigne): string => traduire(`edition_tiers.statut.${s}`);

/** Message d'un avertissement ; un code que le catalogue ne connaît pas est cité tel quel. */
export function messageAvertissementTiers(a: AvertissementEditionTiers): string {
	return (
		chercher(`edition_tiers.avertissement.${a.code}`, { nombre: a.nombre }) ??
		traduire('edition_tiers.avertissement.inconnu', { code: a.code, nombre: a.nombre })
	);
}

/** Information sur les lignes sans tiers écartées, ou `null` s'il n'y en a pas. */
export function messageLignesSansTiers(nombre: number): string | null {
	return nombre > 0 ? traduire('edition_tiers.lignes_sans_tiers', { nombre }) : null;
}

/** Suite à lire : curseur de la page suivante, ou `null` en fin d'édition. */
export function curseurSuivant(e: EditionTiers): string | null {
	return e.edition.suivant;
}

/** Vrai si la page reçue ne contient aucun bloc (rien à afficher ni à exporter). */
export function editionTiersVide(e: EditionTiers): boolean {
	switch (e.nature) {
		case 'balance-agee':
			return e.edition.tiers.length === 0;
		case 'balance':
			return e.edition.lignes.length === 0;
		case 'grand-livre':
		case 'releve':
			return e.edition.blocs.length === 0;
	}
}

const cle = (x: { compte: string; tiers: string }): string => `${x.compte}_${x.tiers}`;

/** Ajoute les éléments de `neuf` que `connus` ne contient pas encore (un curseur rejoué ne duplique rien). */
function ajouter<T extends { compte: string; tiers: string }>(
	connus: readonly T[],
	neuf: readonly T[]
): T[] {
	const vus = new Set(connus.map(cle));
	return [...connus, ...neuf.filter((x) => !vus.has(cle(x)))];
}

/**
 * Édition obtenue en lisant `page` à la suite de `courante` : les blocs sont ajoutés, tout le reste
 * (totaux de toute l'édition, curseur, avertissements) est celui de la page la plus récente.
 * Une page d'une autre nature remplace l'édition.
 */
export function fusionnerPage(courante: EditionTiers, page: EditionTiers): EditionTiers {
	if (courante.nature === 'balance-agee' && page.nature === 'balance-agee') {
		const edition = { ...page.edition, tiers: ajouter(courante.edition.tiers, page.edition.tiers) };
		return { nature: 'balance-agee', edition };
	}
	if (courante.nature === 'balance' && page.nature === 'balance') {
		const edition = {
			...page.edition,
			lignes: ajouter(courante.edition.lignes, page.edition.lignes)
		};
		return { nature: 'balance', edition };
	}
	if (courante.nature === 'grand-livre' && page.nature === 'grand-livre') {
		const edition = {
			...page.edition,
			blocs: ajouter<BlocTiers>(courante.edition.blocs, page.edition.blocs)
		};
		return { nature: 'grand-livre', edition };
	}
	if (courante.nature === 'releve' && page.nature === 'releve') {
		const edition = {
			...page.edition,
			blocs: ajouter<BlocTiers>(courante.edition.blocs, page.edition.blocs)
		};
		return { nature: 'releve', edition };
	}
	return page;
}

/** Éléments regroupés par compte collectif, dans l'ordre reçu (le serveur trie par compte puis tiers). */
export function grouperParCompte<T extends { compte: string }>(
	elements: readonly T[]
): { compte: string; elements: T[] }[] {
	const groupes: { compte: string; elements: T[] }[] = [];
	for (const e of elements) {
		const dernier = groupes[groupes.length - 1];
		if (dernier !== undefined && dernier.compte === e.compte) dernier.elements.push(e);
		else groupes.push({ compte: e.compte, elements: [e] });
	}
	return groupes;
}
