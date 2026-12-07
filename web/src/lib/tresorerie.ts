// Mise en forme de la trésorerie et des relevés (module pur, testé sous `node --test`) : messages des
// avertissements du serveur, libellés des types et des statuts. Aucune règle comptable : le serveur
// calcule soldes et avertissements ; l'interface les traduit sans les recalculer.

import type { AvertissementTresorerie, TypeTresorerie } from './api/tresorerie.ts';
import { afficherMontant } from './editions-affichage.ts';
import { chercher, traduire } from './i18n/index.ts';
import type { Regional } from './regional.ts';

export const libelleTypeTresorerie = (t: TypeTresorerie): string =>
	traduire(`tresorerie.type.${t}`);

/**
 * Message d'un avertissement de trésorerie (solde, arrêté), montants dans le format du dossier. Un code
 * inconnu, ou connu mais dont un détail manque, donne le message général : jamais de valeur du serveur
 * citée sans contrôle.
 */
export function messageAvertissementTresorerie(
	a: AvertissementTresorerie,
	r: Regional,
	numeroCompte?: string
): string {
	const general = traduire('tresorerie.avertissement.inconnu', undefined, r.langue);
	const params: Record<string, string> = {};
	if (a.solde !== undefined) params.solde = `${afficherMontant(a.solde, r)} ${r.devise}`;
	if (a.plafond !== undefined) params.plafond = `${afficherMontant(a.plafond, r)} ${r.devise}`;
	const compte = a.compte ?? numeroCompte;
	if (compte !== undefined) params.compte = compte;
	if (a.code === 'brouillon_ecart_non_cree') {
		const raison =
			a.raison === undefined ? null : chercher(`saisie.motif.${a.raison}`, undefined, r.langue);
		params.raison =
			raison ?? traduire('tresorerie.avertissement.raison_inconnue', undefined, r.langue);
	}
	const exigees: Record<string, readonly string[]> = {
		caisse_solde_crediteur: ['solde'],
		portefeuille_solde_crediteur: ['solde'],
		caisse_plafond_depasse: ['solde', 'plafond'],
		virement_interne_non_solde: ['solde', 'compte'],
		compte_ecart_non_designe: [],
		brouillon_ecart_non_cree: ['raison']
	};
	const requis = exigees[a.code];
	if (requis === undefined || requis.some((k) => params[k] === undefined)) return general;
	return chercher(`tresorerie.avertissement.${a.code}`, params, r.langue) ?? general;
}

/** Message d'un avertissement ou d'une alerte de relevé (code stable), sinon le message général. */
export function messageAvertissementReleve(code: string, nombre?: number): string {
	const general = traduire('releve.avertissement.inconnu');
	return (
		chercher(`releve.avertissement.${code}`, nombre === undefined ? undefined : { nombre }) ??
		general
	);
}

/** Message d'une alerte de ligne (`libelle_formule`, `caractere_bidirectionnel`). */
export function messageAlerteLigne(code: string): string {
	return chercher(`releve.alerte.${code}`) ?? traduire('releve.alerte.inconnue');
}

export function libelleStatutLigne(statut: string): string {
	return chercher(`releve.statut.${statut}`) ?? statut;
}

/** Texte de lecture d'une fraction de lignes : « 12 sur 20 ». */
export const surTotal = (n: number, total: number): string =>
	traduire('releve.sur_total', { n, total });

/**
 * Ligne d'un fichier de relevé à afficher : le texte est celui du fichier, rendu par `{texte}` de
 * Svelte (échappé) dans un `<bdi>` ; jamais en HTML. Cette fonction ne fait que couper une longueur
 * d'affichage excessive, sans rien interpréter.
 */
export function texteCourt(texte: string, max = 200): string {
	const caracteres = [...texte];
	return caracteres.length <= max ? texte : `${caracteres.slice(0, max).join('')}…`;
}

/**
 * Motif d'abandon d'une ligne ou d'une opération ignorée (code stable du serveur) ; un code inconnu donne le
 * message général, jamais le code brut.
 */
export const messageIgnoree = (code: string): string =>
	chercher(`releve.ignoree.${code}`) ??
	chercher(`saisie.motif.${code}`) ??
	traduire('releve.ignoree.inconnu');
