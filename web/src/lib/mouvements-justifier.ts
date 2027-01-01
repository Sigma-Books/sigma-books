// Tableau des mouvements à justifier : filtres lus de l'adresse, libellés des codes stables,
// regroupements d'affichage. Fonctions pures, testées par `node --test`.

import {
	estEtatMouvement,
	type FiltresMouvements,
	type GroupeSynthese,
	type PeriodeSynthese
} from './api/mouvements-justifier.ts';
import { lireUuid } from './api/types.ts';
import { afficherDate } from './dates.ts';
import { chercher, traduire } from './i18n/index.ts';
import { formaterMontantDevise } from './montants.ts';
import type { Regional } from './regional.ts';

/** Filtres de l'adresse (`?exercice=…&periode=…&etat=…&devise=…`) : une valeur illisible est ignorée, jamais transmise. */
export function filtresDepuisAdresse(p: URLSearchParams): FiltresMouvements {
	const devise = (p.get('devise') ?? '').trim().toUpperCase();
	const etat = p.get('etat');
	return {
		exercice: lireUuid(p.get('exercice')),
		periode: lireUuid(p.get('periode')),
		etat: estEtatMouvement(etat) ? etat : null,
		devise: /^[A-Z]{3}$/.test(devise) ? devise : null
	};
}

/** Libellé d'un état de ligne ; un code inconnu s'affiche comme texte. */
export function libelleEtatMouvement(code: string): string {
	return chercher(`mj.etat.${code}`) ?? traduire('fv.code_inconnu', { code });
}

/** Message d'une alerte de libellé (`libelle_formule`, `caractere_bidirectionnel`) : texte de l'interface. */
export function libelleAlerteMouvement(code: string): string {
	return chercher(`releve.alerte.${code}`) ?? traduire('releve.alerte.inconnue');
}

/** Montant dans **sa** devise (jamais celle du dossier par défaut) ; devise illisible : montant seul. */
export function montantDeLigne(montant: string, devise: string | null, r: Regional): string {
	return devise === null ? montant : formaterMontantDevise(montant, { ...r, devise });
}

/** Période affichée : dates (format du dossier) et exercice, ou « hors période ». */
export function libellePeriode(p: PeriodeSynthese | null, r: Regional): string {
	return p === null
		? traduire('mj.hors_periode')
		: traduire('mj.periode', {
				debut: afficherDate(p.debut, r),
				fin: afficherDate(p.fin, r),
				exercice: p.exercice
			});
}

/** Total de lignes d'une synthèse **par devise** : jamais de somme entre devises. */
export function lignesParDevise(
	groupes: readonly GroupeSynthese[]
): { devise: string | null; lignes: number }[] {
	const parDevise = new Map<string | null, number>();
	for (const g of groupes) parDevise.set(g.devise, (parDevise.get(g.devise) ?? 0) + g.lignes);
	return [...parDevise].map(([devise, lignes]) => ({ devise, lignes }));
}
