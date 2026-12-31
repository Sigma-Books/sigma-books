// File de validation : libellés des codes stables, regroupement par pièce, raccourcis clavier et
// contrôle du motif d'une décision. Fonctions pures, testées par `node --test`.
//
// Un code inconnu de cette version de l'interface s'affiche tel quel, **comme du texte** (les gardes de
// l'API n'admettent que `[a-z0-9_]{1,64}`) : jamais de HTML, jamais de libellé venu du serveur.

import { chercher, traduire } from './i18n/index.ts';
import type { Proposition } from './api/file-validation.ts';
import { MOTIF_DECISION_MAX } from './api/file-validation.ts';
import { longueurOctets, texteSur } from './api/texte.ts';
import { lireUuid, type Uuid } from './api/types.ts';
import { depuisUnites, lireCanonique, versUnites } from './montants.ts';

function libelle(cle: string, code: string): string {
	return chercher(`${cle}.${code}`) ?? traduire('fv.code_inconnu', { code });
}

export const libelleNiveau = (niveau: string | null): string =>
	niveau === null ? traduire('fv.niveau.aucun') : libelle('fv.niveau', niveau);
export const libelleRaison = (code: string): string => libelle('fv.raison', code);
export const libelleAlerte = (code: string): string => libelle('fv.alerte', code);
export const libelleOrigine = (code: string): string => libelle('fv.origine', code);
export const libelleEtatPiece = (code: string): string => libelle('fv.etat_piece', code);
export const libelleMotifIneligibilite = (code: string): string => libelle('fv.motif', code);
export const libelleMotifDoublon = (code: string): string => libelle('fv.doublon.motif', code);
export const libelleProposition = (code: string): string => libelle('fv.doublon.proposition', code);
export const libelleDecision = (code: string): string => libelle('fv.doublon.decision', code);

/** Classe d'affichage d'un niveau (la couleur n'est jamais le seul signal : le libellé suit). */
export function classeNiveau(niveau: string | null): 'faible' | 'moyen' | 'eleve' | 'aucun' {
	return niveau === 'faible' || niveau === 'moyen' || niveau === 'eleve' ? niveau : 'aucun';
}

export interface GroupePiece {
	/** Pièce commune aux propositions du groupe, ou `null` (propositions sans pièce). */
	piece: string | null;
	propositions: Proposition[];
}

/**
 * Propositions regroupées par pièce, dans l'ordre de la file (la première occurrence d'une pièce
 * fixe la place du groupe). Les propositions sans pièce forment un groupe à part, en fin de liste.
 */
export function grouperParPiece(propositions: readonly Proposition[]): GroupePiece[] {
	const groupes = new Map<string, GroupePiece>();
	const sansPiece: Proposition[] = [];
	for (const p of propositions) {
		if (p.piece === null) {
			sansPiece.push(p);
			continue;
		}
		const g = groupes.get(p.piece);
		if (g === undefined) groupes.set(p.piece, { piece: p.piece, propositions: [p] });
		else g.propositions.push(p);
	}
	const liste = [...groupes.values()];
	if (sansPiece.length > 0) liste.push({ piece: null, propositions: sansPiece });
	return liste;
}

/** Ordre d'affichage à plat : celui qu'un parcours au clavier suit. */
export function aPlat(groupes: readonly GroupePiece[]): Proposition[] {
	return groupes.flatMap((g) => g.propositions);
}

export type ActionFile =
	'suivante' | 'precedente' | 'page-suivante' | 'page-precedente' | 'corriger' | 'valider';

export interface EvenementFile {
	key: string;
	ctrlKey: boolean;
	metaKey: boolean;
	altKey: boolean;
	shiftKey: boolean;
	isComposing?: boolean;
	/** Touche maintenue enfoncée (répétition automatique du clavier). */
	repeat?: boolean;
	/** Le focus est dans un champ de saisie, une liste de choix ou une zone de texte. */
	surChamp: boolean;
	/** Une confirmation (rejet) est ouverte : aucun raccourci de la file ne s'applique. */
	confirmation?: boolean;
}

/**
 * Action du clavier, ou `null` (la touche garde son effet). Navigation : `j` ou ↓ et `k` ou ↑ ;
 * pages de l'image : `]` et `[` ; `c` ouvre la correction ; **Ctrl+Entrée valide** (comme il enregistre
 * à la saisie, spec §7.1) : une écriture validée est définitive, jamais une simple lettre, jamais
 * depuis un champ de saisie ni par répétition de touche.
 */
export function actionFile(e: EvenementFile): ActionFile | null {
	if (e.isComposing === true || e.altKey || e.metaKey) return null;
	// Pendant une confirmation (rejet), le focus peut être sur un bouton : aucune touche ne valide,
	// ne change de proposition (la saisie du motif serait perdue) ni ne corrige.
	if (e.confirmation === true) return null;
	// Une validation est définitive : jamais depuis un champ de saisie, jamais par répétition d'une
	// touche maintenue (un nouvel appui est exigé pour chaque validation).
	if (e.key === 'Enter') {
		return e.ctrlKey && !e.shiftKey && !e.surChamp && e.repeat !== true ? 'valider' : null;
	}
	if (e.surChamp || e.ctrlKey || e.shiftKey) return null;
	switch (e.key) {
		case 'j':
		case 'ArrowDown':
			return 'suivante';
		case 'k':
		case 'ArrowUp':
			return 'precedente';
		case ']':
			return 'page-suivante';
		case '[':
			return 'page-precedente';
		case 'c':
			return 'corriger';
		default:
			return null;
	}
}

/**
 * Motif d'une décision, d'un rejet ou d'un retraitement : mêmes règles que le serveur (texte non vide,
 * 1000 octets au plus, sans caractère de contrôle ni de format : `texteSur`). Un motif collé avec un
 * caractère invisible (U+200B, U+202E…) est refusé ici, avant l'envoi.
 */
export function motifDecisionAdmis(motif: string): boolean {
	return motif.trim() !== '' && longueurOctets(motif) <= MOTIF_DECISION_MAX && texteSur(motif);
}

/**
 * Le serveur n'a qu'un seul refus `400` pour un motif (vide, trop long, caractère interdit) : sur
 * cet écran, tout `400` d'une action à motif est un motif refusé (le corps est construit par l'écran).
 */
export const refusDeMotif = (erreur: { statut: number | null; code?: string }): boolean =>
	erreur.statut === 400 && erreur.code !== 'lot_trop_grand';

/** Indice de la proposition voisine (`delta` = ±1), borné à la liste ; `-1` si la liste est vide. */
export function voisine(
	liste: readonly Proposition[],
	courante: string | null,
	delta: 1 | -1
): number {
	if (liste.length === 0) return -1;
	const i = liste.findIndex((p) => p.brouillon === courante);
	if (i < 0) return delta === 1 ? 0 : liste.length - 1;
	return Math.min(liste.length - 1, Math.max(0, i + delta));
}

/**
 * Rôles pour lesquels l'écran propose « Valider » : administrateur et valideur (comme
 * `ROLES_VALIDATION_LOT`). Un collaborateur ne valide que par délégation : la décision reste celle du
 * serveur, l'écran masque seulement l'action.
 */
export const ROLES_VALIDER: readonly string[] = ['administrateur', 'valideur'];

export const peutValider = (role: string): boolean => ROLES_VALIDER.includes(role);

/** Élément à focaliser après le retrait d'une proposition : la voisine, sinon la liste (jamais `body`). */
export function cibleFocus(restantes: readonly Proposition[], index: number): string {
	const p = restantes[Math.min(Math.max(index, 0), restantes.length - 1)];
	return p === undefined ? 'liste-propositions' : `proposition-${p.brouillon}`;
}

// --- Lot des « élevés » (PR 16c) ---------------------------------------------------------------

/**
 * Une proposition entre dans le lot seulement si elle est de niveau « élevé » **et** éligible
 * d'après la file (`eligible_lot`, calculée par le serveur qui la rejoue sous verrou). Aucun autre
 * niveau n'est jamais choisi, ni par défaut ni par « tout sélectionner ».
 */
export const selectionnable = (p: Proposition): boolean => p.niveau === 'eleve' && p.eligible_lot;

/**
 * Sélection « tous les élevés éligibles », dans l'ordre d'affichage, **bornée** au plafond de
 * l'instance (`limites.lot_eleves_max`, lu de l'API). Rend aussi le nombre d'éligibles laissés de côté.
 */
export function choisirLot(
	propositions: readonly Proposition[],
	plafond: number
): { ids: string[]; laissees: number } {
	const eligibles = propositions.filter(selectionnable);
	const n = Math.max(0, plafond);
	return {
		ids: eligibles.slice(0, n).map((p) => p.brouillon),
		laissees: Math.max(0, eligibles.length - n)
	};
}

/** Sélection bascule d'une proposition ; jamais au-delà du plafond ni hors des propositions éligibles. */
export function basculer(selection: readonly string[], p: Proposition, plafond: number): string[] {
	if (selection.includes(p.brouillon)) return selection.filter((id) => id !== p.brouillon);
	if (!selectionnable(p) || selection.length >= plafond) return [...selection];
	return [...selection, p.brouillon];
}

/** Propositions de la sélection encore présentes dans la file **et** éligibles (rien d'obsolète n'est envoyé). */
export function propositionsDuLot(
	propositions: readonly Proposition[],
	selection: readonly string[]
): Proposition[] {
	const choisies = new Set(selection);
	return propositions.filter((p) => choisies.has(p.brouillon) && selectionnable(p));
}

export interface TotalDuLot {
	nombre: number;
	/** Un total par devise : jamais de somme entre devises. */
	montants: { devise: string; total: string }[];
}

/**
 * Nombre et montant total (somme des débits, décimaux exacts en chaînes) du lot. Les propositions
 * d'un dossier sont toutes dans **sa** devise de tenue (`devise`) : un seul total, mais le calcul
 * est par devise. `null` si un montant est illisible : le total ne doit jamais être sous-estimé en
 * silence, la confirmation n'est alors pas proposée.
 */
export function totalDuLot(
	propositions: readonly Proposition[],
	devise: string
): TotalDuLot | null {
	let somme = 0n;
	for (const p of propositions) {
		const lu = lireCanonique(p.total_debit);
		if (lu === null) return null;
		somme += versUnites(lu);
	}
	return {
		nombre: propositions.length,
		montants: propositions.length === 0 ? [] : [{ devise, total: depuisUnites(somme) }]
	};
}

/**
 * Libellé du code d'un refus du lot (409 `lot_refuse`) : motifs de la validation et de l'éligibilité
 * (`saisie.motif.*`, puis `fv.motif.*`) ; un code inconnu s'affiche comme texte.
 */
export function libelleRefusLot(code: string): string {
	return (
		chercher(`saisie.motif.${code}`) ??
		chercher(`fv.motif.${code}`) ??
		traduire('fv.code_inconnu', { code })
	);
}

/**
 * Refus d'un lot (409 `lot_refuse`) regroupés par proposition, dans l'ordre du serveur : libellé de la
 * proposition (texte non fiable, `null` si elle n'est plus dans la file affichée) et libellé de
 * chacun de ses codes (une proposition peut en porter plusieurs : tous ceux de la première étape
 * qui la refuse).
 */
export function refusLisibles(
	propositions: readonly Proposition[],
	refus: readonly { ecriture: string; code: string }[]
): { libelle: string | null; motifs: string[] }[] {
	const libelles = new Map(propositions.map((p) => [p.brouillon as string, p.libelle]));
	const groupes = new Map<string, string[]>();
	for (const r of refus) {
		groupes.set(r.ecriture, [...(groupes.get(r.ecriture) ?? []), libelleRefusLot(r.code)]);
	}
	return [...groupes].map(([id, motifs]) => ({ libelle: libelles.get(id) ?? null, motifs }));
}

/**
 * Lot **figé** à l'ouverture de la confirmation : ce que l'utilisateur lit (nombre, montants) est
 * exactement ce qui part. Une copie : une modification ultérieure de la file ou de la sélection ne
 * la change jamais.
 */
export interface LotFige {
	/** Brouillons et versions **affichées** au moment de la confirmation, dans l'ordre de la file. */
	elements: readonly { readonly brouillon: Uuid; readonly version: number }[];
	nombre: number;
	total: TotalDuLot;
}

export type RaisonSansLot = 'vide' | 'trop_grand' | 'montant_illisible' | 'identifiant_illisible';

/** Fige le lot ; sinon la raison pour laquelle il ne peut pas être proposé (jamais un lot partiel). */
export function figerLot(
	propositions: readonly Proposition[],
	devise: string,
	plafond: number
): { lot: LotFige } | { raison: RaisonSansLot } {
	if (propositions.length === 0) return { raison: 'vide' };
	if (propositions.length > plafond) return { raison: 'trop_grand' };
	const total = totalDuLot(propositions, devise);
	if (total === null) return { raison: 'montant_illisible' };
	const elements: { brouillon: Uuid; version: number }[] = [];
	for (const p of propositions) {
		const id = lireUuid(p.brouillon);
		if (id === null) return { raison: 'identifiant_illisible' };
		elements.push({ brouillon: id, version: p.version });
	}
	return {
		lot: Object.freeze({ elements: Object.freeze(elements), nombre: elements.length, total })
	};
}

/**
 * Vrai si la confirmation ouverte porte toujours sur le lot affiché : mêmes brouillons, mêmes
 * versions, même ordre que la sélection courante, et pas plus que le plafond. Sinon l'écran ferme la
 * confirmation (jamais un lot différent de celui qui a été lu).
 */
export function lotInchange(
	lot: LotFige,
	courant: readonly Proposition[],
	plafond: number
): boolean {
	return (
		lot.nombre > 0 &&
		lot.nombre <= plafond &&
		lot.elements.length === courant.length &&
		lot.elements.every(
			(e, i) => e.brouillon === courant[i].brouillon && e.version === courant[i].version
		)
	);
}

export function messageSansLot(raison: RaisonSansLot): string {
	switch (raison) {
		case 'vide':
			return traduire('fv.lot.sans.vide');
		case 'trop_grand':
			return traduire('fv.lot.sans.trop_grand');
		case 'montant_illisible':
			return traduire('fv.lot.sans.montant_illisible');
		case 'identifiant_illisible':
			return traduire('fv.lot.sans.identifiant_illisible');
	}
}
export const messageLotChange = (): string => traduire('fv.lot.change');
