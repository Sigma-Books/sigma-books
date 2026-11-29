// Saisie des conditions de règlement, de l'assistant d'échéances et des révisions : lecture des
// champs du formulaire et corps des requêtes. Module pur, testé sous `node --test`.
//
// Aucune règle d'échéancier ici : le serveur contrôle les termes (dernier terme = solde, somme des
// pourcentages sous 100, délais), calcule les échéances et décide du statut. Les contrôles ci-dessous
// ne sont que ceux de la forme d'une saisie (nombre lisible, date réelle, texte non vide) : ils
// évitent un aller-retour, ils ne le remplacent pas.

import type {
	Condition,
	EcheancesEcriture,
	EcheancesTiers,
	CorpsCondition,
	CorpsRevision,
	DelaiTerme,
	Terme,
	ValeurTerme
} from './api/echeancier.ts';
import { corpsRevision } from './api/echeancier.ts';
import { estDateIso } from './dates.ts';
import { chercher, nombreEtUnite, traduire } from './i18n/index.ts';
import {
	diagnostiquerMontant,
	formaterMontantDevise,
	formaterNombre,
	lireMontant
} from './montants.ts';
import { motifSur } from './parametres-fiscaux.ts';
import { localeDe, separateurs, type Regional } from './regional.ts';

/** Rôles auxquels l'interface propose le paramétrage des conditions (masquage seulement : le serveur décide, Cedar `l3-c6-parametrer-tiers`). */
export const ROLES_CONDITIONS: readonly string[] = ['administrateur', 'valideur'];

/** Bornes de forme de la condition (migration `0510`, `routes/echeancier.rs`). */
export const CODE_CONDITION_MAX = 20;
export const LIBELLE_CONDITION_MAX = 100;
export const TERMES_MAX = 50;

/** Terme en cours de saisie : tout est du texte tel que tapé. */
export interface TermeSaisi {
	valeur: ValeurTerme;
	/** Pourcentage ou montant fixe, selon la saisie du locale du dossier ; vide pour le solde. */
	montant: string;
	delai: DelaiTerme;
	/** Nombre de jours (entier), vide = 0. */
	jours: string;
	/** Jour du mois suivant (0 à 31), pour `jour_du_mois_suivant` seulement. */
	jour: string;
}

export interface ConditionSaisie {
	code: string;
	libelle: string;
	termes: TermeSaisi[];
}

export function termeVide(valeur: ValeurTerme = 'solde'): TermeSaisi {
	return { valeur, montant: '', delai: 'jours', jours: '0', jour: '' };
}

export function conditionVide(): ConditionSaisie {
	return { code: '', libelle: '', termes: [termeVide()] };
}

export type ProblemeCondition =
	| { champ: 'code' | 'libelle' | 'termes'; code: 'vide' | 'trop_long' | 'trop_de_termes' }
	| { champ: 'terme'; rang: number; code: 'montant' | 'jours' | 'jour' };

const ENTIER = /^\d{1,9}$/;

/**
 * Pourcentage saisi (locale du dossier) en chaîne canonique : jusqu'à six décimales, quelle que
 * soit l'échelle de la devise de tenue (un pourcentage n'est pas un montant).
 */
export function lirePourcentage(saisie: string, r: Regional): string | null {
	const lecture = diagnostiquerMontant(saisie, { ...r, decimales: 6 });
	return lecture.ok ? lecture.montant : null;
}

export type ResultatCondition =
	{ ok: true; corps: CorpsCondition } | { ok: false; problemes: ProblemeCondition[] };

function termeDeSaisie(t: TermeSaisi, rang: number, r: Regional): Terme | ProblemeCondition {
	let montant: string | undefined;
	if (t.valeur !== 'solde') {
		const lu =
			t.valeur === 'pourcentage' ? lirePourcentage(t.montant, r) : lireMontant(t.montant, r);
		if (lu === null) return { champ: 'terme', rang, code: 'montant' };
		montant = lu;
	}
	const jours = t.jours.trim() === '' ? '0' : t.jours.trim();
	if (!ENTIER.test(jours)) return { champ: 'terme', rang, code: 'jours' };
	const terme: Terme = { valeur: t.valeur, delai: t.delai, jours: Number(jours) };
	if (montant !== undefined) terme.montant = montant;
	if (t.delai === 'jour_du_mois_suivant') {
		const jour = t.jour.trim() === '' ? '0' : t.jour.trim();
		if (!/^\d{1,2}$/.test(jour) || Number(jour) > 31) return { champ: 'terme', rang, code: 'jour' };
		terme.jour = Number(jour);
	}
	return terme;
}

/** Termes saisis en termes du corps, ou les problèmes de forme de la saisie. */
export function termesDeSaisie(
	saisis: readonly TermeSaisi[],
	r: Regional
): { termes: Terme[]; problemes: ProblemeCondition[] } {
	const termes: Terme[] = [];
	const problemes: ProblemeCondition[] = [];
	saisis.forEach((t, i) => {
		const lu = termeDeSaisie(t, i, r);
		if ('champ' in lu) problemes.push(lu);
		else termes.push(lu);
	});
	if (saisis.length === 0) problemes.push({ champ: 'termes', code: 'vide' });
	if (saisis.length > TERMES_MAX) problemes.push({ champ: 'termes', code: 'trop_de_termes' });
	return { termes, problemes };
}

/** Corps de la création d'une condition, ou les problèmes de forme (le serveur contrôle le reste). */
export function corpsCondition(saisie: ConditionSaisie, r: Regional): ResultatCondition {
	const problemes: ProblemeCondition[] = [];
	const code = saisie.code.trim();
	const libelle = saisie.libelle.trim();
	if (code === '') problemes.push({ champ: 'code', code: 'vide' });
	else if ([...code].length > CODE_CONDITION_MAX)
		problemes.push({ champ: 'code', code: 'trop_long' });
	if (libelle === '') problemes.push({ champ: 'libelle', code: 'vide' });
	else if ([...libelle].length > LIBELLE_CONDITION_MAX) {
		problemes.push({ champ: 'libelle', code: 'trop_long' });
	}
	const lus = termesDeSaisie(saisie.termes, r);
	problemes.push(...lus.problemes);
	return problemes.length === 0
		? { ok: true, corps: { code, libelle, termes: lus.termes } }
		: { ok: false, problemes };
}

/** Message d'un problème de forme (clé `echeancier.probleme.*`). */
export function messageProbleme(p: ProblemeCondition): string {
	const cle =
		p.champ === 'terme'
			? `echeancier.probleme.terme_${p.code}`
			: `echeancier.probleme.${p.champ}_${p.code}`;
	const texte = chercher(cle, p.champ === 'terme' ? { rang: p.rang + 1 } : {});
	return texte ?? traduire('erreur.refus');
}

// --- Affichage d'un terme ---------------------------------------------------------------------

/** Libellé d'un terme tel que le serveur le décrit : valeur puis délai (valeurs du catalogue). */
export function decrireTerme(t: Terme, r: Regional): string {
	const { decimal } = separateurs(localeDe(r));
	let valeur: string;
	if (t.valeur === 'solde') valeur = traduire('echeancier.terme.solde');
	else if (t.valeur === 'pourcentage') {
		valeur = traduire('echeancier.terme.pourcentage', {
			valeur: formaterNombre(t.montant ?? '', 0, decimal, null)
		});
	} else {
		valeur = traduire('echeancier.terme.fixe', {
			valeur: formaterMontantDevise(t.montant ?? '0', r)
		});
	}
	const duree = nombreEtUnite(t.jours, 'jour');
	const fin = t.delai === 'jour_du_mois_suivant' && (t.jour ?? 0) === 0 ? '_fin' : '';
	const delai = chercher(`echeancier.delai.${t.delai}${fin}`, { duree, jour: t.jour ?? 0 });
	return `${valeur}, ${delai ?? t.delai}`;
}

export function decrireCondition(c: Condition, r: Regional): string[] {
	return c.termes.map((t) => decrireTerme(t, r));
}

// --- Statut et situation ----------------------------------------------------------------------

/** Libellé du statut (calculé par le serveur) ; un code inconnu est rendu tel quel. */
export function libelleStatut(statut: string): string {
	return chercher(`echeancier.statut.${statut}`) ?? statut;
}

export function libelleSituation(situation: string): string {
	return chercher(`echeancier.situation.${situation}`) ?? situation;
}

// --- Révision ---------------------------------------------------------------------------------

export type ProblemeRevision = 'date' | 'motif';

export type ResultatRevision =
	{ ok: true; corps: CorpsRevision } | { ok: false; problemes: ProblemeRevision[] };

/** Corps de la révision, ou les problèmes de forme (date réelle, motif non vide et sûr). */
export function revisionDeSaisie(
	position: number,
	nouvelle: string,
	motif: string
): ResultatRevision {
	const problemes: ProblemeRevision[] = [];
	if (!estDateIso(nouvelle)) problemes.push('date');
	if (!motifSur(motif)) problemes.push('motif');
	return problemes.length === 0
		? { ok: true, corps: corpsRevision(position, nouvelle, motif) }
		: { ok: false, problemes };
}

/**
 * Remplace, dans l'écriture que la réponse cite, les lignes que le serveur vient de rendre (la
 * ligne révisée, avec son échéance effective et sa révision) ; les autres lignes sont gardées.
 */
export function remplacerLignes(
	ecritures: readonly EcheancesEcriture[],
	rendue: EcheancesEcriture
): EcheancesEcriture[] {
	return ecritures.map((e) =>
		e.id === rendue.id
			? {
					...e,
					lignes: e.lignes.map((l) => rendue.lignes.find((r) => r.position === l.position) ?? l)
				}
			: e
	);
}

// --- Échéancier d'un tiers : regroupement des pages ---------------------------------------------

/** Lignes de l'échéancier d'un tiers regroupées par écriture, avec numéros et libellés. */
export interface EcheancesRegroupees {
	ecritures: EcheancesEcriture[];
	/** Numéro de chaque écriture (le serveur le rend avec chaque ligne de l'échéancier d'un tiers). */
	numeros: Map<string, string>;
	/** Libellé de chaque écriture : texte libre, affiché en `<bdi>`. */
	libelles: Map<string, string>;
}

export function echeancesVides(): EcheancesRegroupees {
	return { ecritures: [], numeros: new Map(), libelles: new Map() };
}

/**
 * Ajoute une page de l'échéancier d'un tiers : les lignes sont regroupées par écriture (une écriture
 * peut courir sur deux pages), une ligne déjà connue est remplacée par la plus récente. Aucun
 * calcul : statut, situation et retard viennent du serveur.
 */
export function ajouterPageEcheances(
	deja: EcheancesRegroupees,
	page: EcheancesTiers
): EcheancesRegroupees {
	const ecritures = deja.ecritures.map((e) => ({ ...e, lignes: [...e.lignes] }));
	const numeros = new Map(deja.numeros);
	const libelles = new Map(deja.libelles);
	for (const { ecriture, numero, date_comptable, libelle, ...ligne } of page.lignes) {
		numeros.set(ecriture, numero);
		libelles.set(ecriture, libelle);
		let groupe = ecritures.find((e) => e.id === ecriture);
		if (groupe === undefined) {
			groupe = { id: ecriture, date_comptable, au: page.au, lignes: [] };
			ecritures.push(groupe);
		}
		const i = groupe.lignes.findIndex((l) => l.position === ligne.position);
		if (i < 0) groupe.lignes.push(ligne);
		else groupe.lignes[i] = ligne;
	}
	return { ecritures, numeros, libelles };
}
