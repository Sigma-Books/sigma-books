<!--
	Liste paginée des tiers du dossier. La recherche (code ou nom) et les filtres (actif ou archivé,
	type) sont appliqués par le SERVEUR sur tous les tiers du dossier, pas sur les pages déjà
	chargées ; le bouton « Charger les tiers suivants » lit la page suivante du même filtre. Jamais
	« tout charger ». Colonnes d'après Tryton (`party_tree.xml:5-7` : code, nom) et Odoo
	(`res_partner_views.xml:19-30` et filtre « Archivé » `:330`) ; type et compte collectif : choix
	Sigma. Les types proposés au filtre viennent des comptes collectifs de l'API (`types_tiers`).

	Le texte cherché est un nom, donc une donnée personnelle : il vit dans l'état du composant et ne
	part que dans la requête à l'API (paramètre `q`, 200 caractères au plus). Il n'entre ni dans
	l'adresse de l'interface (aucune navigation, aucun `goto`), ni dans un stockage du navigateur, ni
	dans la console. Frappe temporisée : une requête par pause, jamais une par touche ; la réponse
	tardive d'un ancien filtre est jetée.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { resolve } from '$app/paths';
	import type { Compte } from '#lib/api/referentiel.ts';
	import type { PageTiers } from '#lib/api/tiers.ts';
	import { listerPageTiers, RECHERCHE_TIERS_MAX, TAILLE_PAGE_TIERS } from '#lib/api/tiers.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import { ChargeurTiers } from '#lib/chargeur-tiers.ts';
	import {
		FILTRE_PAR_DEFAUT,
		filtreServeur,
		libelleStatutTiers,
		libelleTypeTiers,
		messageTiers,
		rechercheAdmissible,
		typesTiersAdmis,
		type FiltreTiers
	} from '#lib/tiers.ts';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		/** Première page, lue avec le filtre par défaut (`filtreServeur(FILTRE_PAR_DEFAUT)`). */
		premiere: PageTiers;
		/** Plan de comptes, ou `null` s'il n'a pas pu être lu : le filtre par type est alors masqué. */
		comptes: readonly Compte[] | null;
		peutCreer: boolean;
	}

	let { cabinet, dossier, premiere, comptes, peutCreer }: Props = $props();

	/** Pause de frappe avant d'interroger le serveur. */
	const DELAI_FRAPPE_MS = 300;

	let filtre = $state<FiltreTiers>({ ...FILTRE_PAR_DEFAUT });
	// Filtre des pages déjà lues : la page suivante suit le même filtre que la première, même si la
	// saisie a changé entre-temps.
	let applique = $state.raw(filtreServeur(FILTRE_PAR_DEFAUT));

	const chargeur = new ChargeurTiers(
		{
			lirePage: (apres) =>
				listerPageTiers(api, cabinet, dossier, apres, TAILLE_PAGE_TIERS, applique)
		},
		() => (vue = chargeur.vue),
		(() => premiere)()
	);
	let vue = $state(chargeur.vue);
	onMount(() => () => chargeur.detruire());

	const types = $derived(comptes === null ? [] : typesTiersAdmis(comptes));
	const rechercheOk = $derived(rechercheAdmissible(filtre.recherche));
	const filtreActif = $derived(
		applique.q !== undefined || applique.actif !== true || applique.type !== undefined
	);
	const aucunTiersDuTout = $derived(
		applique.q === undefined && applique.actif === undefined && applique.type === undefined
	);

	// Chaque changement du filtre (saisie valide) repart de la première page, après une pause.
	let premierPassage = true;
	$effect(() => {
		const saisi = { ...filtre };
		if (premierPassage) {
			premierPassage = false;
			return;
		}
		if (!rechercheAdmissible(saisi.recherche)) return;
		const minuteur = setTimeout(() => {
			applique = filtreServeur(saisi);
			chargeur.recommencer();
			void chargeur.charger();
		}, DELAI_FRAPPE_MS);
		return () => clearTimeout(minuteur);
	});

	// Texte annoncé aux lecteurs d'écran, mis à jour 800 ms après le dernier changement.
	let annonce = $state('');
	let premiereAnnonce = true;
	$effect(() => {
		const texte = vue.enCours
			? 'Chargement des tiers.'
			: `${vue.tiers.length} tiers chargé(s)${vue.suite !== null ? ', d’autres restent à charger' : ''}.`;
		if (premiereAnnonce) {
			premiereAnnonce = false;
			return;
		}
		const minuteur = setTimeout(() => (annonce = texte), 800);
		return () => clearTimeout(minuteur);
	});
</script>

<form
	class="grille-filtre"
	role="search"
	aria-label="Rechercher dans les tiers"
	onsubmit={(e) => e.preventDefault()}
>
	<div class="champ">
		<label for="tiers-recherche">Code ou nom</label>
		<input
			id="tiers-recherche"
			type="search"
			autocomplete="off"
			maxlength={RECHERCHE_TIERS_MAX}
			aria-describedby={rechercheOk ? 'tiers-recherche-aide' : 'tiers-recherche-erreur'}
			aria-invalid={!rechercheOk}
			bind:value={filtre.recherche}
		/>
		<span id="tiers-recherche-aide" class="aide">
			Cherche sur tous les tiers du dossier, sans tenir compte de la casse.
		</span>
		{#if !rechercheOk}
			<span id="tiers-recherche-erreur" class="erreur-champ" role="alert">
				La recherche ne peut contenir ni caractère de contrôle ni plus de {RECHERCHE_TIERS_MAX} caractères.
			</span>
		{/if}
	</div>
	<div class="champ">
		<label for="tiers-statut">Statut</label>
		<select id="tiers-statut" bind:value={filtre.statut}>
			<option value="actifs">Actifs</option>
			<option value="archives">Archivés</option>
			<option value="tous">Tous</option>
		</select>
	</div>
	{#if types.length > 0}
		<div class="champ">
			<label for="tiers-type">Type</label>
			<select id="tiers-type" bind:value={filtre.type}>
				<option value="">Tous les types</option>
				{#each types as t (t)}
					<option value={t}>{libelleTypeTiers(t)}</option>
				{/each}
			</select>
		</div>
	{/if}
</form>

<!-- Annonce différée : une phrase par pause, jamais une par touche. -->
<p class="sr-only" role="status">{annonce}</p>
<p class="aide">
	{vue.tiers.length} tiers chargé(s){vue.suite !== null ? ' ; d’autres restent à charger' : ''}. La
	recherche et les filtres sont appliqués par le serveur ; le texte cherché n’est ni mis dans
	l’adresse ni conservé par le navigateur.
</p>

{#if vue.erreur}
	<div class="message message-erreur" role="alert">
		<p>La suite de la liste n’a pas pu être chargée. {messageTiers(vue.erreur, 'liste')}</p>
	</div>
{/if}

{#if vue.tiers.length === 0 && vue.suite === null}
	{#if vue.enCours}
		<p role="status">Chargement des tiers…</p>
	{:else if aucunTiersDuTout}
		<p>Ce dossier n’a encore aucun tiers.</p>
	{:else}
		<p>Aucun tiers ne correspond{filtreActif ? ' à ces critères' : ''}.</p>
	{/if}
	{#if peutCreer && !vue.enCours}
		<p>
			<a class="bouton" href={resolve(`tiers/fiche/?cabinet=${cabinet}&dossier=${dossier}`)}>
				{aucunTiersDuTout ? 'Créer le premier tiers' : 'Nouveau tiers'}
			</a>
		</p>
	{/if}
{:else}
	<div class="defilement" role="region" aria-label="Tiers du dossier" tabindex="-1">
		<table class="table-edition">
			<caption class="sr-only">Tiers du dossier, par ordre alphabétique du nom</caption>
			<thead>
				<tr>
					<th scope="col">Code</th>
					<th scope="col">Nom</th>
					<th scope="col">Type</th>
					<th scope="col">Compte collectif</th>
					<th scope="col">Statut</th>
				</tr>
			</thead>
			<tbody>
				{#each vue.tiers as t (t.id)}
					<tr>
						<th scope="row" class="mono">
							<a href={resolve(`tiers/fiche/?cabinet=${cabinet}&dossier=${dossier}&tiers=${t.id}`)}>
								{t.code}
							</a>
						</th>
						<td><bdi>{t.nom}</bdi></td>
						<td>{libelleTypeTiers(t.type)}</td>
						<td class="mono">{t.compte_collectif}</td>
						<td>
							{#if t.actif}{libelleStatutTiers(true)}{:else}<span class="badge">
									{libelleStatutTiers(false)}
								</span>{/if}
						</td>
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
	{#if vue.suite !== null}
		<p>
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={vue.enCours}
				onclick={() => chargeur.charger()}
			>
				{vue.enCours ? 'Chargement…' : 'Charger les tiers suivants'}
			</button>
		</p>
	{/if}
	{#if peutCreer}
		<p>
			<a
				class="bouton bouton-secondaire"
				href={resolve(`tiers/fiche/?cabinet=${cabinet}&dossier=${dossier}`)}
			>
				Nouveau tiers
			</a>
		</p>
	{/if}
{/if}

<style>
	.erreur-champ {
		color: var(--couleur-erreur);
		font-size: var(--taille-petite);
	}
</style>
