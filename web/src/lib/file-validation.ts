// File de validation : libellés des codes stables, regroupement par pièce, raccourcis clavier et
// contrôle du motif d'une décision. Fonctions pures, testées par `node --test`.
//
// Un code inconnu de cette version de l'interface s'affiche tel quel, **comme du texte** (les gardes de
// l'API n'admettent que `[a-z0-9_]{1,64}`) : jamais de HTML, jamais de libellé venu du serveur.

import { chercher, traduire } from './i18n/index.ts';
import type { Proposition } from './api/file-validation.ts';
import { MOTIF_DECISION_MAX } from './api/file-validation.ts';
import { longueurOctets, texteSur } from './api/texte.ts';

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
export const refusDeMotif = (erreur: { statut: number | null }): boolean => erreur.statut === 400;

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
