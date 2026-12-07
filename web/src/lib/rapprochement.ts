// Mise en forme du rapprochement (module pur, testé sous `node --test`) : messages des codes du serveur,
// sélection indicative du pointage manuel. Aucune règle comptable : le serveur contrôle le pointage
// (même compte, signe, résiduel, somme égale des deux côtés), calcule les niveaux de suggestion et
// l'état ; la somme des lignes choisies n'est qu'un repère de lecture.

import type {
	Candidat,
	CorpsPointage,
	LigneComptable,
	LigneReleveARapprocher
} from './api/rapprochement.ts';
import { chercher, traduire } from './i18n/index.ts';
import { additionnerSignes, depuisUnites, lireCanonique, versUnitesSigne } from './montants.ts';

export const libelleNiveau = (niveau: string): string =>
	chercher(`rapprochement.niveau.${niveau}`) ?? niveau;

export const libelleOrigine = (origine: string): string =>
	chercher(`rapprochement.origine.${origine}`) ?? origine;

/** Message d'un avertissement du rapprochement (code stable), sinon le message général. */
export const messageAvertissementRapprochement = (code: string): string =>
	chercher(`rapprochement.avertissement.${code}`) ??
	traduire('rapprochement.avertissement.inconnu');

/** Motif d'abandon d'une ligne ignorée (code stable), sinon le message général. */
export const messageIgnoree = (code: string): string =>
	chercher(`rapprochement.ignoree.${code}`) ??
	chercher(`saisie.motif.${code}`) ??
	traduire('rapprochement.ignoree.inconnu');

export const libelleSourceOuverture = (source: string): string =>
	chercher(`rapprochement.source.${source}`) ?? source;

export const libelleQualiteReleve = (qualite: string): string =>
	chercher(`rapprochement.qualite.${qualite}`) ?? qualite;

// --- Sélection du pointage manuel -------------------------------------------------------------

/** Une ligne choisie : son résiduel signé, et l'ampleur saisie (positive) si le pointage est partiel. */
export interface Choix {
	/** Résiduel signé de la ligne (positif : entrée d'argent, débit). */
	residuel: string;
	/** Montant du lien saisi, canonique positif ; absent : tout le résiduel. */
	montant?: string;
}

/** Montant signé retenu pour une ligne choisie : le résiduel, ou le montant saisi avec le signe de la ligne. */
export function montantRetenu(c: Choix): string {
	if (c.montant === undefined) return c.residuel;
	const m = lireCanonique(c.montant);
	if (m === null) return c.residuel;
	return c.residuel.startsWith('-') && m !== '0' ? `-${m}` : m;
}

export interface EcartPointage {
	releve: string;
	ecritures: string;
	/** Différence (relevé moins écritures) ; nulle quand le pointage est équilibré. */
	difference: string;
	equilibre: boolean;
}

/** Somme indicative des deux côtés ; le serveur recalcule et refuse un pointage déséquilibré. */
export function ecartPointage(
	releve: readonly Choix[],
	ecritures: readonly Choix[]
): EcartPointage {
	const r = additionnerSignes(releve.map(montantRetenu));
	const e = additionnerSignes(ecritures.map(montantRetenu));
	const diff = versUnitesSigne(r) - versUnitesSigne(e);
	return {
		releve: r,
		ecritures: e,
		difference: depuisUnites(diff),
		equilibre: diff === 0n && releve.length > 0 && ecritures.length > 0
	};
}

/** Le montant du lien saisi est partiel quand il est plus petit que le résiduel (en valeur absolue). */
export function estPartiel(c: Choix): boolean {
	if (c.montant === undefined) return false;
	const m = lireCanonique(c.montant);
	if (m === null) return false;
	const r = c.residuel.startsWith('-') ? c.residuel.slice(1) : c.residuel;
	return versUnitesSigne(m) < versUnitesSigne(r);
}

export const cleEcriture = (l: Pick<LigneComptable, 'ecriture' | 'position'>): string =>
	`${l.ecriture}:${l.position}`;

/**
 * Corps du pointage : le `montant` saisi est envoyé TEL QUEL (positif : le serveur lui donne le signe de la
 * ligne), même s'il atteint ou dépasse le résiduel : le serveur tranche (`pointage_residuel_depasse`), et
 * l'écart indicatif affiché (`montantRetenu`) est celui de ce qui part. Sans montant saisi, la ligne entre
 * pour tout son résiduel.
 */
const envoye = (montant: string | undefined): { montant?: string } => {
	const lu = montant === undefined ? null : lireCanonique(montant);
	return lu === null ? {} : { montant: lu };
};

export function corpsDepuisSelection(
	releve: readonly { ligne: LigneReleveARapprocher; montant?: string }[],
	ecritures: readonly { ligne: LigneComptable; montant?: string }[]
): CorpsPointage {
	return {
		releve: releve.map(({ ligne, montant }) => ({
			ligne: ligne.id,
			...envoye(montant)
		})),
		ecritures: ecritures.map(({ ligne, montant }) => ({
			ecriture: ligne.ecriture,
			position: ligne.position,
			...envoye(montant)
		}))
	};
}

/**
 * Candidat d'une suggestion repris comme sélection : la ligne d'écriture correspondante parmi celles
 * déjà lues, ou `null` (elle n'est pas dans la page affichée). Le montant proposé est celui du serveur.
 */
export function ligneDuCandidat(
	c: Pick<Candidat, 'ecriture' | 'position'>,
	lues: readonly LigneComptable[]
): LigneComptable | null {
	return lues.find((l) => l.ecriture === c.ecriture && l.position === c.position) ?? null;
}

/** Module du montant signé (sans signe), pour pré-remplir un lien partiel proposé par le serveur. */
export const absolu = (montant: string): string =>
	montant.startsWith('-') ? montant.slice(1) : montant;

/**
 * Clés de `selection` qui existent encore parmi `presentes` : après une relecture (un pointage, une rupture
 * ou une proposition validée ont changé les résiduels), une ligne qui a disparu ne reste pas sélectionnée.
 */
export function selectionRestante(
	selection: ReadonlySet<string>,
	presentes: readonly string[]
): Set<string> {
	const connues = new Set(presentes);
	return new Set([...selection].filter((cle) => connues.has(cle)));
}

/** Montants de lien saisis qui concernent encore une ligne présente. */
export function montantsRestants(
	montants: Readonly<Record<string, string>>,
	presentes: readonly string[]
): Record<string, string> {
	const connues = new Set(presentes);
	return Object.fromEntries(Object.entries(montants).filter(([cle]) => connues.has(cle)));
}
