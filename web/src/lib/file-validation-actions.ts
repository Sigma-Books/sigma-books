// Actions de la file de validation : un seul envoi à la fois, la version de l'écriture **affichée**,
// et un refus qui ne perd rien de la saisie. Sans SvelteKit : testé par `node --test`.

import type { ClientApi } from './api/client.ts';
import { validerBrouillon, type Validation } from './api/brouillard.ts';
import { ErreurApi } from './api/erreurs.ts';
import {
	deciderDoublon,
	type DecisionPaire,
	type ResultatDecision
} from './api/file-validation.ts';
import type { Uuid } from './api/types.ts';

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

/** Motif à garder après une issue : effacé seulement si la décision a été prise. */
export function motifApres<T>(issue: Issue<T>, motif: string): string {
	return issue.statut === 'fait' ? '' : motif;
}

/** « Recharger la file » n'a de sens que si l'écriture a changé depuis son affichage. */
export function proposerRechargement(erreur: ErreurApi): boolean {
	return erreur.statut === 409 && erreur.detail?.motif === 'brouillon_perime';
}
