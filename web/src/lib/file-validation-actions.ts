// Actions de la file de validation : un seul envoi à la fois, la version de l'écriture **affichée**,
// et un refus qui ne perd rien de la saisie. Sans SvelteKit : testé par `node --test`.

import type { ClientApi } from './api/client.ts';
import { validerBrouillon, type Validation } from './api/brouillard.ts';
import { ErreurApi } from './api/erreurs.ts';
import {
	deciderDoublon,
	rejeterProposition,
	validerLotEleves,
	type ElementLotEleves,
	type ResultatLotEleves,
	retraiterPiece,
	type DecisionPaire,
	type ResultatDecision,
	type ResultatRejet
} from './api/file-validation.ts';
import type { Piece } from './api/pieces.ts';
import type { Uuid } from './api/types.ts';
import type { IssueSensible } from './fraicheur.ts';

/** Verrou d'envoi : tant qu'une action est en cours, la suivante est ignorée (double clic, touche répétée). */
export interface Verrou {
	pris: boolean;
}

export type Issue<T> =
	{ statut: 'fait'; valeur: T } | { statut: 'ignoree' } | { statut: 'refusee'; erreur: ErreurApi };

async function sousVerrou<T>(verrou: Verrou, travail: () => Promise<T>): Promise<Issue<T>> {
	if (verrou.pris) return { statut: 'ignoree' };
	verrou.pris = true;
	try {
		return { statut: 'fait', valeur: await travail() };
	} catch (e) {
		if (!(e instanceof ErreurApi)) throw e;
		return { statut: 'refusee', erreur: e };
	} finally {
		verrou.pris = false;
	}
}

/** Valide l'écriture avec **sa** version (celle de l'écriture lue et affichée). */
export function validerEcriture(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	ecriture: { id: Uuid; version: number },
	verrou: Verrou
): Promise<Issue<Validation>> {
	return sousVerrou(verrou, () =>
		validerBrouillon(api, cabinet, dossier, ecriture.id, ecriture.version)
	);
}

/** Décision humaine sur une paire de pièces (la fusion est définitive : l'écran la confirme deux fois). */
export function decisionDoublon(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	piece: Uuid,
	decision: {
		autre: Uuid;
		couche: number;
		decision: DecisionPaire;
		conservee?: Uuid;
		motif: string;
	},
	verrou: Verrou
): Promise<Issue<ResultatDecision>> {
	return sousVerrou(verrou, () => deciderDoublon(api, cabinet, dossier, piece, decision));
}

/**
 * Rejet d'une proposition (acte humain explicite, motif obligatoire). Avec la version du brouillon
 * **affiché** ; un seul envoi à la fois.
 */
export function rejetProposition(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	ecriture: { id: Uuid; version: number },
	motif: string,
	verrou: Verrou
): Promise<Issue<ResultatRejet>> {
	return sousVerrou(verrou, () =>
		rejeterProposition(api, cabinet, dossier, ecriture.id, ecriture.version, motif)
	);
}

/** Retraitement d'une pièce rendue au traitement manuel (motif obligatoire, un seul envoi à la fois). */
export function retraitementPiece(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	piece: Uuid,
	motif: string,
	verrou: Verrou
): Promise<Issue<Piece>> {
	return sousVerrou(verrou, () => retraiterPiece(api, cabinet, dossier, piece, motif));
}

/** Exécute une action sensible (session fraîche) : `executerSensible` de la coquille, injecté. */
export type Sensible = <T>(travail: () => Promise<T>) => Promise<IssueSensible<T>>;

export type IssueLot = Issue<ResultatLotEleves> | { statut: 'reauthentification_annulee' };

/**
 * Validation du lot des « élevés » : **un seul envoi à la fois**, sous le verrou **pendant** la
 * ré-authentification aussi (un second clic ne lance rien). Chaque élément porte la version de la
 * proposition **affichée**. Tout ou rien : une `refusee` (409 `lot_refuse`, 400 `lot_trop_grand`, 403…)
 * n'a rien validé.
 */
export function validationLotEleves(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	elements: readonly ElementLotEleves[],
	verrou: Verrou,
	sensible: Sensible
): Promise<IssueLot> {
	return sousVerrou(verrou, () =>
		sensible(() => validerLotEleves(api, cabinet, dossier, elements))
	).then((issue): IssueLot => {
		if (issue.statut !== 'fait') return issue;
		return issue.valeur.fait
			? { statut: 'fait', valeur: issue.valeur.valeur }
			: { statut: 'reauthentification_annulee' };
	});
}

/** Motif à garder après une issue : effacé seulement si la décision a été prise. */
export function motifApres<T>(issue: Issue<T>, motif: string): string {
	return issue.statut === 'fait' ? '' : motif;
}

/**
 * Refus 409 pour lesquels recharger la file a un sens : l'état a changé depuis l'affichage (écriture
 * modifiée, proposition déjà rejetée ou plus rejetable, doublon déjà décidé, pièce déjà absorbée ou
 * qui n'est plus en traitement manuel). Les autres refus (quarantaine, fusion sans effet) ne s'en
 * trouvent pas changés.
 */
const MOTIFS_A_RECHARGER: readonly string[] = [
	'brouillon_perime',
	'proposition_non_rejetable',
	'proposition_deja_rejetee',
	'doublon_deja_decide',
	'piece_deja_absorbee',
	'piece_non_retraitable'
];

/** « Recharger la file » n'a de sens que si l'état a changé depuis l'affichage. */
export function proposerRechargement(erreur: ErreurApi): boolean {
	return (
		erreur.statut === 409 &&
		erreur.detail?.motif != null &&
		MOTIFS_A_RECHARGER.includes(erreur.detail.motif)
	);
}
