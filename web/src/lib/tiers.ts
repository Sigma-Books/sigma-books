// Fiche et liste des tiers : présentation seulement (ADR 0031). Aucune règle comptable ici.
//
// Ce module met en forme ce que l'utilisateur a tapé (formulaires, corps JSON des requêtes), traduit
// les filtres de la liste en paramètres du serveur (qui cherche et filtre seul), choisit les messages français des codes du serveur et lit les types
// d'identifiants dans le pack pays de l'API. Les contrôles de forme (`diagnostiquer*`) sont un
// confort, qui reprend les bornes du serveur : le serveur décide de tout (compatibilité du type et
// du compte collectif, unicité du code, doublons, conditions de l'archivage, de la fusion et de
// l'anonymisation) et son refus est affiché tel quel. Module pur, testé sous `node --test`.
//
// Valeurs personnelles : ce module ne les écrit jamais dans un message ni un journal ; ses
// messages ne contiennent que des libellés du catalogue et des bornes.

import { ErreurApi, messageErreur } from './api/erreurs.ts';
import { messageMetier } from './api/messages.ts';
import type { TypeIdentifiant, PackPays } from './api/pays.ts';
import type { Compte } from './api/referentiel.ts';
import type { Resultat } from './api/resultat.ts';
import {
	ETAPES_ANONYMISATION,
	rechercheTiersValide,
	TYPES_CONTACT,
	type AvertissementTiers,
	type CompteBancaireTiers,
	type CorpsAdresseTiers,
	type CorpsCompteBancaire,
	type CorpsContactTiers,
	type CorpsCreationTiers,
	type ComptesBancairesTiers,
	type CorpsModificationTiers,
	type EnteteTiers,
	type EtapeAnonymisation,
	type FicheTiers,
	type FiltreServeurTiers
} from './api/tiers.ts';
import { chercher, traduire } from './i18n/index.ts';

// --- Bornes du serveur (confort : `crates/api/src/serveur/routes/tiers.rs`) ----------------------

export const BORNES = {
	code: 20,
	nom: 200,
	motif: 200,
	libelle: 100,
	rue: 200,
	codePostal: 20,
	ville: 100,
	valeurContact: 200,
	valeurIdentifiant: 64,
	numero: 64,
	etablissement: 200,
	adresses: 20,
	contacts: 50,
	comptes: 20
} as const;

const MOTIF_CODE = /^[A-Z0-9._-]{1,20}$/;
const MOTIF_DEVISE = /^[A-Z]{3}$/;
const MOTIF_PAYS = /^[A-Z]{2}$/;

/** Longueur en caractères (points de code), comme un champ de saisie la compte. */
const longueur = (texte: string): number => [...texte].length;

// --- Libellés ----------------------------------------------------------------------------------

function libelle(prefixe: string, valeur: string): string {
	return chercher(`${prefixe}.${valeur}`) ?? valeur;
}

export const libelleTypeTiers = (type: string): string => libelle('tiers.type', type);
export const libelleTypeContact = (type: string): string => libelle('tiers.contact', type);
export const libelleStatutTiers = (actif: boolean): string =>
	traduire(actif ? 'tiers.statut.actif' : 'tiers.statut.archive');

/** Libellé d'un type d'identifiant (légal ou bancaire) d'après la liste de l'API, sinon le code. */
export function libelleTypeIdentifiant(
	code: string,
	types: readonly TypeIdentifiant[] | null
): string {
	return types?.find((t) => t.code === code)?.libelle ?? code;
}

// --- Types d'identifiants de l'API -------------------------------------------------------------

/**
 * Types d'identifiants légaux admis pour le pays du dossier, lus dans le pack pays de l'API.
 * `null` si le pack n'a pas pu être lu (il est lisible par tout rôle du cabinet) ou si le pays n'y
 * figure pas : l'interface n'en propose alors aucun nouveau, elle n'en invente jamais.
 */
export function typesIdentifiantsLegaux(
	pack: PackPays | null,
	pays: string
): readonly TypeIdentifiant[] | null {
	return pack?.pays.find((p) => p.code === pays)?.identifiants ?? null;
}

/** Types d'identifiants bancaires du pack, ou `null` si le pack n'a pas pu être lu. */
export function typesIdentifiantsBancaires(
	pack: PackPays | null
): readonly TypeIdentifiant[] | null {
	return pack?.identifiants_bancaires ?? null;
}

/**
 * Types qu'une ligne d'identifiant peut choisir : ceux de l'API, plus le type déjà porté par la
 * ligne (une valeur existante reste modifiable même si l'API ne liste pas ses types).
 */
export function typesProposes(
	connus: readonly TypeIdentifiant[] | null,
	courant: string
): TypeIdentifiant[] {
	const liste = [...(connus ?? [])];
	if (courant !== '' && !liste.some((t) => t.code === courant)) {
		liste.push({ code: courant, libelle: courant });
	}
	return liste;
}

// --- Liste : filtres (portés par le serveur) ----------------------------------------------------

export type StatutFiltre = 'actifs' | 'archives' | 'tous';

export interface FiltreTiers {
	recherche: string;
	statut: StatutFiltre;
	/** Type de tiers, ou chaîne vide pour tous. */
	type: string;
}

export const FILTRE_PAR_DEFAUT: FiltreTiers = { recherche: '', statut: 'actifs', type: '' };

/**
 * Le texte cherché est-il admissible ? Vide : aucune recherche (valide). Sinon 1 à 200 caractères
 * sans caractère de contrôle ni de format, comme le serveur (confort : il décide et refuse en 400).
 */
export function rechercheAdmissible(texte: string): boolean {
	const net = texte.trim();
	return net === '' || rechercheTiersValide(net);
}

/**
 * Paramètres de la liste que le serveur applique (recherche du code ou du nom, actifs ou archivés,
 * type) : la recherche et les filtres portent sur tous les tiers du dossier, pas sur les pages déjà
 * chargées. La recherche est une donnée personnelle (un nom) : elle ne va que dans la requête à
 * l'API, jamais dans l'adresse de l'interface ni dans un stockage du navigateur.
 */
export function filtreServeur(filtre: FiltreTiers): FiltreServeurTiers {
	const parametres: FiltreServeurTiers = {};
	const q = filtre.recherche.trim();
	if (q !== '') parametres.q = q;
	if (filtre.statut !== 'tous') parametres.actif = filtre.statut === 'actifs';
	if (filtre.type !== '') parametres.type = filtre.type;
	return parametres;
}

/**
 * Cibles qu'on **propose** pour fusionner `source` : les tiers lus (déjà actifs et filtrés par le
 * serveur) autres que la source, quels que soient leur type et leur compte collectif (un même tiers
 * client et fournisseur est le doublon le plus courant : Tryton `party/party.py:1191-1270`
 * n'avertit que sur le nom et l'identifiant fiscal ; ADR 0031 point 6, amendement du 2026-11-28).
 * Simple aide au choix : le serveur contrôle seul (409 `fusion_chainee`).
 */
export function candidatsFusion(liste: readonly EnteteTiers[], source: EnteteTiers): EnteteTiers[] {
	return liste.filter((t) => t.id !== source.id);
}

/**
 * Comptes proposés comme compte collectif : ceux que l'API marque collectifs et actifs, et, quand un
 * type est choisi, ceux qui l'admettent (`types_tiers`, marque `tiers` du référentiel du dossier).
 */
export function comptesCollectifs(comptes: readonly Compte[], type: string = ''): Compte[] {
	return comptes
		.filter((c) => c.collectif === true && c.actif && (type === '' || c.types_tiers.includes(type)))
		.sort((a, b) => a.numero.localeCompare(b.numero, 'fr', { numeric: true }));
}

/**
 * Types de tiers qu'au moins un compte collectif actif admet, d'après l'API (jamais une liste en
 * dur), par ordre alphabétique de leur libellé. Le serveur contrôle seul la compatibilité d'une
 * fiche (compte et type).
 */
export function typesTiersAdmis(comptes: readonly Compte[]): string[] {
	const types = new Set(comptesCollectifs(comptes).flatMap((c) => c.types_tiers));
	return [...types].sort((a, b) => libelleTypeTiers(a).localeCompare(libelleTypeTiers(b), 'fr'));
}

/**
 * Le compte `numero` admet-il ce type ? Vrai si aucun type n'est choisi ou si le compte n'est pas
 * dans le plan lu (le serveur décide alors seul).
 */
export function compteAdmetType(comptes: readonly Compte[], numero: string, type: string): boolean {
	const compte = comptes.find((c) => c.numero === numero);
	return type === '' || compte === undefined || compte.types_tiers.includes(type);
}

// --- Fiche : formulaire ------------------------------------------------------------------------

export interface LigneIdentifiant {
	type: string;
	valeur: string;
}

export interface LigneAdresse {
	/** Identifiant de la ligne existante ; absent pour une ligne ajoutée. */
	id?: string;
	libelle: string;
	rue: string;
	codePostal: string;
	ville: string;
	region: string;
	pays: string;
}

export interface LigneContact {
	id?: string;
	type: string;
	valeur: string;
	nom: string;
}

export interface FormulaireFiche {
	code: string;
	nom: string;
	type: string;
	compteCollectif: string;
	devise: string;
	assujettiTva: boolean;
	soumisRetenue: boolean;
	identifiants: LigneIdentifiant[];
	adresses: LigneAdresse[];
	contacts: LigneContact[];
}

export function formulaireVide(): FormulaireFiche {
	return {
		code: '',
		nom: '',
		type: '',
		compteCollectif: '',
		devise: '',
		assujettiTva: false,
		soumisRetenue: false,
		identifiants: [],
		adresses: [],
		contacts: []
	};
}

export function adresseVide(): LigneAdresse {
	return { libelle: '', rue: '', codePostal: '', ville: '', region: '', pays: '' };
}

export function contactVide(): LigneContact {
	return { type: TYPES_CONTACT[0], valeur: '', nom: '' };
}

export function formulaireDepuis(f: FicheTiers): FormulaireFiche {
	return {
		code: f.code,
		nom: f.nom,
		type: f.type,
		compteCollectif: f.compte_collectif,
		devise: f.devise ?? '',
		assujettiTva: f.assujetti_tva,
		soumisRetenue: f.soumis_retenue,
		identifiants: f.identifiants.map((i) => ({ type: i.type, valeur: i.valeur })),
		adresses: f.adresses.map((a) => ({
			id: a.id,
			libelle: a.libelle ?? '',
			rue: a.rue ?? '',
			codePostal: a.code_postal ?? '',
			ville: a.ville ?? '',
			region: a.region ?? '',
			pays: a.pays ?? ''
		})),
		contacts: f.contacts.map((c) => ({
			id: c.id,
			type: c.type,
			valeur: c.valeur,
			nom: c.nom ?? ''
		}))
	};
}

export type CodeProbleme =
	| 'obligatoire'
	| 'trop_long'
	| 'forme_code'
	| 'forme_devise'
	| 'forme_pays'
	| 'type_en_double'
	| 'ligne_vide'
	| 'trop_de_lignes';

/** `champ` : `nom`, `code`, `type`, `compte`, `devise`, ou `<liste>:<rang>[:<champ>]`. */
export interface ProblemeFiche {
	champ: string;
	code: CodeProbleme;
	max?: number;
}

export function messageProbleme(p: { code: CodeProbleme; max?: number }): string {
	return traduire(`tiers.probleme.${p.code}`, { max: p.max ?? 0 });
}

function borne(problemes: ProblemeFiche[], champ: string, valeur: string, max: number): void {
	if (longueur(valeur.trim()) > max) problemes.push({ champ, code: 'trop_long', max });
}

/** Contrôles de forme de la fiche (création : `creation`). Liste vide : la fiche peut être envoyée. */
export function diagnostiquerFiche(f: FormulaireFiche, creation: boolean): ProblemeFiche[] {
	const p: ProblemeFiche[] = [];
	if (f.nom.trim() === '') p.push({ champ: 'nom', code: 'obligatoire' });
	else borne(p, 'nom', f.nom, BORNES.nom);
	if (f.type === '') p.push({ champ: 'type', code: 'obligatoire' });
	if (f.compteCollectif === '') p.push({ champ: 'compte', code: 'obligatoire' });
	if (creation && f.code.trim() !== '' && !MOTIF_CODE.test(f.code.trim())) {
		p.push({ champ: 'code', code: 'forme_code' });
	}
	if (f.devise.trim() !== '' && !MOTIF_DEVISE.test(f.devise.trim().toUpperCase())) {
		p.push({ champ: 'devise', code: 'forme_devise' });
	}
	const vus = new Set<string>();
	f.identifiants.forEach((l, i) => {
		const champ = `identifiants:${i}`;
		if (l.type === '') p.push({ champ: `${champ}:type`, code: 'obligatoire' });
		else if (vus.has(l.type)) p.push({ champ: `${champ}:type`, code: 'type_en_double' });
		vus.add(l.type);
		if (l.valeur.trim() === '') p.push({ champ: `${champ}:valeur`, code: 'obligatoire' });
		else borne(p, `${champ}:valeur`, l.valeur, BORNES.valeurIdentifiant);
	});
	if (f.adresses.length > BORNES.adresses) {
		p.push({ champ: 'adresses', code: 'trop_de_lignes', max: BORNES.adresses });
	}
	f.adresses.forEach((a, i) => {
		const champ = `adresses:${i}`;
		const vide = [a.libelle, a.rue, a.codePostal, a.ville, a.region, a.pays].every(
			(v) => v.trim() === ''
		);
		if (vide) p.push({ champ, code: 'ligne_vide' });
		borne(p, `${champ}:libelle`, a.libelle, BORNES.libelle);
		borne(p, `${champ}:rue`, a.rue, BORNES.rue);
		borne(p, `${champ}:codePostal`, a.codePostal, BORNES.codePostal);
		borne(p, `${champ}:ville`, a.ville, BORNES.ville);
		borne(p, `${champ}:region`, a.region, BORNES.ville);
		if (a.pays.trim() !== '' && !MOTIF_PAYS.test(a.pays.trim().toUpperCase())) {
			p.push({ champ: `${champ}:pays`, code: 'forme_pays' });
		}
	});
	if (f.contacts.length > BORNES.contacts) {
		p.push({ champ: 'contacts', code: 'trop_de_lignes', max: BORNES.contacts });
	}
	f.contacts.forEach((c, i) => {
		const champ = `contacts:${i}`;
		if (c.valeur.trim() === '') p.push({ champ: `${champ}:valeur`, code: 'obligatoire' });
		else borne(p, `${champ}:valeur`, c.valeur, BORNES.valeurContact);
		borne(p, `${champ}:nom`, c.nom, BORNES.nom);
	});
	return p;
}

// --- Fiche : corps des requêtes ----------------------------------------------------------------

const net = (v: string): string => v.trim();
const facultatif = (v: string): string | undefined => (net(v) === '' ? undefined : net(v));

/** Corps de la création d'après un formulaire sans problème. */
export function corpsCreation(f: FormulaireFiche): CorpsCreationTiers {
	const corps: CorpsCreationTiers = {
		nom: net(f.nom),
		type: f.type,
		compte_collectif: f.compteCollectif,
		assujetti_tva: f.assujettiTva,
		soumis_retenue: f.soumisRetenue
	};
	if (net(f.code) !== '') corps.code = net(f.code);
	if (net(f.devise) !== '') corps.devise = net(f.devise).toUpperCase();
	return corps;
}

function adresseCorps(a: LigneAdresse): CorpsAdresseTiers {
	const corps: CorpsAdresseTiers = {};
	if (a.id !== undefined) corps.id = a.id;
	const champs = {
		libelle: facultatif(a.libelle),
		rue: facultatif(a.rue),
		code_postal: facultatif(a.codePostal),
		ville: facultatif(a.ville),
		region: facultatif(a.region),
		pays: facultatif(a.pays)?.toUpperCase()
	};
	for (const [cle, valeur] of Object.entries(champs)) {
		if (valeur !== undefined) (corps as Record<string, string>)[cle] = valeur;
	}
	return corps;
}

function contactCorps(c: LigneContact): CorpsContactTiers {
	const corps: CorpsContactTiers = { type: c.type, valeur: net(c.valeur) };
	if (c.id !== undefined) corps.id = c.id;
	const nom = facultatif(c.nom);
	if (nom !== undefined) corps.nom = nom;
	return corps;
}

const identifiantsCorps = (l: readonly LigneIdentifiant[]) =>
	l.map((i) => ({ type: i.type, valeur: net(i.valeur) }));

/**
 * Corps de la modification : seuls les champs changés par rapport à `avant` (la fiche telle que le
 * serveur l'a rendue). Une liste changée part **entière** (le serveur la substitue à l'existante).
 * `null` si rien n'a changé : aucune requête n'est alors envoyée.
 */
export function corpsModification(
	avant: FormulaireFiche,
	apres: FormulaireFiche
): CorpsModificationTiers | null {
	const corps: CorpsModificationTiers = {};
	if (net(apres.nom) !== net(avant.nom)) corps.nom = net(apres.nom);
	if (apres.type !== avant.type) corps.type = apres.type;
	if (apres.compteCollectif !== avant.compteCollectif)
		corps.compte_collectif = apres.compteCollectif;
	const devise = net(apres.devise).toUpperCase();
	if (devise !== net(avant.devise).toUpperCase()) corps.devise = devise === '' ? null : devise;
	if (apres.assujettiTva !== avant.assujettiTva) corps.assujetti_tva = apres.assujettiTva;
	if (apres.soumisRetenue !== avant.soumisRetenue) corps.soumis_retenue = apres.soumisRetenue;
	const change = (a: unknown, b: unknown) => JSON.stringify(a) !== JSON.stringify(b);
	if (change(identifiantsCorps(avant.identifiants), identifiantsCorps(apres.identifiants))) {
		corps.identifiants = identifiantsCorps(apres.identifiants);
	}
	if (change(avant.adresses.map(adresseCorps), apres.adresses.map(adresseCorps))) {
		corps.adresses = apres.adresses.map(adresseCorps);
	}
	if (change(avant.contacts.map(contactCorps), apres.contacts.map(contactCorps))) {
		corps.contacts = apres.contacts.map(contactCorps);
	}
	return Object.keys(corps).length === 0 ? null : corps;
}

/**
 * Les champs du formulaire diffèrent-ils entre deux versions de la fiche ? Un changement qui ne
 * touche aucun champ du formulaire (statut archivé, avertissements) n'en est pas un.
 */
export function formulaireModifie(avant: FicheTiers, apres: FicheTiers): boolean {
	return corpsModification(formulaireDepuis(avant), formulaireDepuis(apres)) !== null;
}

export type SuiteRelecture = 'identique' | 'adopter' | 'perimee';

/**
 * Que faire du formulaire quand la fiche reçue change (relecture après une action sensible) :
 * `identique` (aucun champ du formulaire n'a changé : on garde les saisies), `adopter` (la fiche
 * a changé et le formulaire n'a aucune saisie non enregistrée : on le recrée depuis elle), `perimee`
 * (la fiche a changé et le formulaire a des saisies non enregistrées : on les garde, mais elles
 * visent peut-être des lignes disparues, l'enregistrement est suspendu jusqu'à décision).
 */
export function suiteRelecture(e: {
	base: FicheTiers;
	nouvelle: FicheTiers;
	/** Formulaire tel que `base` l'a rendu. */
	avant: FormulaireFiche;
	/** Formulaire tel que l'utilisateur l'a laissé. */
	courant: FormulaireFiche;
}): SuiteRelecture {
	if (!formulaireModifie(e.base, e.nouvelle)) return 'identique';
	return corpsModification(e.avant, e.courant) === null ? 'adopter' : 'perimee';
}

/**
 * Les coordonnées bancaires relues diffèrent-elles de celles affichées ? Si oui, la section est
 * recréée (ses lignes citent des identifiants que le serveur a peut-être effacés) ; sinon les
 * saisies non enregistrées sont conservées.
 */
export function bancairesChanges(
	avant: Resultat<ComptesBancairesTiers> | null,
	apres: Resultat<ComptesBancairesTiers> | null
): boolean {
	if (avant === null || apres === null) return avant !== apres;
	if (avant.ok && apres.ok) {
		return comptesChanges(lignesComptes(avant.valeur.comptes), lignesComptes(apres.valeur.comptes));
	}
	if (!avant.ok && !apres.ok) return avant.erreur.statut !== apres.erreur.statut;
	return true;
}

// --- Coordonnées bancaires ---------------------------------------------------------------------

export interface LigneCompte {
	id?: string;
	type: string;
	numero: string;
	etablissement: string;
	devise: string;
}

export function compteVide(): LigneCompte {
	return { type: '', numero: '', etablissement: '', devise: '' };
}

export function lignesComptes(comptes: readonly CompteBancaireTiers[]): LigneCompte[] {
	return comptes.map((c) => ({
		id: c.id,
		type: c.type,
		numero: c.numero,
		etablissement: c.etablissement ?? '',
		devise: c.devise ?? ''
	}));
}

export function diagnostiquerComptes(lignes: readonly LigneCompte[]): ProblemeFiche[] {
	const p: ProblemeFiche[] = [];
	if (lignes.length > BORNES.comptes) {
		p.push({ champ: 'comptes', code: 'trop_de_lignes', max: BORNES.comptes });
	}
	lignes.forEach((l, i) => {
		const champ = `comptes:${i}`;
		if (l.type === '') p.push({ champ: `${champ}:type`, code: 'obligatoire' });
		if (l.numero.trim() === '') p.push({ champ: `${champ}:numero`, code: 'obligatoire' });
		else borne(p, `${champ}:numero`, l.numero, BORNES.numero);
		borne(p, `${champ}:etablissement`, l.etablissement, BORNES.etablissement);
		if (l.devise.trim() !== '' && !MOTIF_DEVISE.test(l.devise.trim().toUpperCase())) {
			p.push({ champ: `${champ}:devise`, code: 'forme_devise' });
		}
	});
	return p;
}

export function corpsComptes(lignes: readonly LigneCompte[]): CorpsCompteBancaire[] {
	return lignes.map((l) => {
		const corps: CorpsCompteBancaire = { type: l.type, numero: net(l.numero) };
		if (l.id !== undefined) corps.id = l.id;
		const etablissement = facultatif(l.etablissement);
		if (etablissement !== undefined) corps.etablissement = etablissement;
		const devise = facultatif(l.devise)?.toUpperCase();
		if (devise !== undefined) corps.devise = devise;
		return corps;
	});
}

/** Vrai si la liste de lignes diffère de celle que le serveur a rendue (rien à envoyer sinon). */
export function comptesChanges(
	avant: readonly LigneCompte[],
	apres: readonly LigneCompte[]
): boolean {
	return JSON.stringify(corpsComptes(avant)) !== JSON.stringify(corpsComptes(apres));
}

// --- Avertissements et erreurs -----------------------------------------------------------------

/**
 * Message d'un avertissement du serveur (doublon, forme d'un courriel, différences de fusion).
 * Jamais bloquant. Un code inconnu a un message général. Aucune valeur de la fiche n'y figure.
 */
export function messageAvertissement(
	a: AvertissementTiers,
	typesIdentifiants: readonly TypeIdentifiant[] | null
): string {
	const connu = chercher(`tiers.avertissement.${a.code}`, {
		type: a.type === undefined ? '' : libelleTypeIdentifiant(a.type, typesIdentifiants)
	});
	return connu ?? traduire('tiers.avertissement.inconnu');
}

export type ContexteErreur =
	'liste' | 'fiche' | 'comptes' | 'archivage' | 'fusion' | 'rupture' | 'anonymisation';

/**
 * Message d'une erreur de l'API pour les écrans de tiers. Le serveur décide ; l'interface ne fait
 * que traduire : un 403 (rôle, ou session non fraîche après la nouvelle tentative) et un 404 ont
 * leur texte, le motif d'un 409 ou d'un 422 son message, sinon le message général du code.
 */
export function messageTiers(erreur: ErreurApi, contexte: ContexteErreur): string {
	if (erreur.statut === 403) return traduire('tiers.erreur.interdit');
	if (erreur.statut === 404) return traduire('tiers.erreur.introuvable');
	if (erreur.statut === 400 && (contexte === 'fiche' || contexte === 'comptes')) {
		return traduire(contexte === 'fiche' ? 'tiers.erreur.classement' : 'tiers.erreur.comptes');
	}
	if (erreur.statut === 409 && erreur.detail?.motif === 'aucun_changement') {
		if (contexte === 'rupture') return traduire('tiers.erreur.rupture_sans_fusion');
		if (contexte === 'anonymisation') return traduire('tiers.erreur.etape_deja_faite');
		if (contexte === 'archivage') return traduire('tiers.erreur.archivage_sans_changement');
	}
	const motif = erreur.detail?.motif;
	if (motif === undefined || motif === null) return messageErreur(erreur);
	return messageMetier(erreur);
}

/** Une réponse 2xx illisible : l'action a pu avoir lieu, l'interface ne la rejoue jamais seule. */
export function actionPossiblementFaite(erreur: ErreurApi): boolean {
	return erreur.code === 'reponse_invalide' && erreur.statut !== null && erreur.statut < 300;
}

// --- Anonymisation : confirmation en deux temps -------------------------------------------------

export interface ConfirmationAnonymisation {
	etape: EtapeAnonymisation;
	/** Case « je comprends que c'est irréversible » cochée. */
	comprend: boolean;
	/** Code du tiers retapé par l'administrateur. */
	saisieCode: string;
	/** Code du tiers (non personnel). */
	code: string;
}

/**
 * Le second temps de la confirmation est franchi : la case est cochée et, pour l'étape complète
 * (nom et identifiants effacés), le code du tiers est retapé. Ne dit rien des conditions de
 * l'anonymisation : le serveur les contrôle seul.
 */
export function confirmationAnonymisationValide(c: ConfirmationAnonymisation): boolean {
	if (!c.comprend) return false;
	return c.etape === 'contact' || c.saisieCode.trim() === c.code;
}

/**
 * Étapes d'anonymisation encore à faire d'après la fiche (`anonymisation`, étapes faites), dans
 * l'ordre des étapes. L'étape complète comprend l'étape contact (ADR 0031 point 7, amendement du
 * 2026-11-28) : faite, elle les clôt toutes les deux. Présentation seulement : le serveur refuse
 * une étape déjà faite (409 `aucun_changement`).
 */
export function etapesRestantes(faites: readonly EtapeAnonymisation[]): EtapeAnonymisation[] {
	const complete = faites.includes('complete');
	return ETAPES_ANONYMISATION.filter((e) =>
		e === 'complete' ? !complete : !complete && !faites.includes('contact')
	);
}

/** Motif d'archivage, de fusion ou de rupture : texte libre non vide, borné. */
export function diagnostiquerMotif(motif: string): ProblemeFiche | null {
	if (motif.trim() === '') return { champ: 'motif', code: 'obligatoire' };
	if (longueur(motif.trim()) > BORNES.motif) {
		return { champ: 'motif', code: 'trop_long', max: BORNES.motif };
	}
	return null;
}
