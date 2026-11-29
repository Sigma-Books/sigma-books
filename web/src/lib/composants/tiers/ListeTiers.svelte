<!--
	Liste paginée des tiers du dossier. L'API pagine par curseur et ne cherche ni ne filtre : la
	recherche (code ou nom) et les filtres (actif ou archivé, type) portent sur les tiers déjà
	chargés, et le bouton « Charger les tiers suivants » lit la page suivante. Jamais « tout charger ».
	Colonnes d'après Tryton (`party_tree.xml:5-7` : code, nom) et Odoo (`res_partner_views.xml:19-30`
	et filtre « Archivé » `:330`) ; type et compte collectif : choix Sigma. Le filtre ne va pas dans
	l'adresse : aucune valeur personnelle dans l'URL.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { resolve } from '$app/paths';
	import type { PageTiers } from '#lib/api/tiers.ts';
	import { listerPageTiers, TYPES_TIERS } from '#lib/api/tiers.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import { ChargeurTiers } from '#lib/chargeur-tiers.ts';
	import {
		FILTRE_PAR_DEFAUT,
		filtrerTiers,
		libelleStatutTiers,
		libelleTypeTiers,
		messageTiers,
		type FiltreTiers
	} from '#lib/tiers.ts';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		premiere: PageTiers;
		peutCreer: boolean;
	}

	let { cabinet, dossier, premiere, peutCreer }: Props = $props();

	const chargeur = new ChargeurTiers(
		{ lirePage: (apres) => listerPageTiers(api, cabinet, dossier, apres) },
		() => (vue = chargeur.vue),
		(() => premiere)()
	);
	let vue = $state(chargeur.vue);
	onMount(() => () => chargeur.detruire());

	let filtre = $state<FiltreTiers>({ ...FILTRE_PAR_DEFAUT });
	const visibles = $derived(filtrerTiers(vue.tiers, filtre));
	// Texte annoncé aux lecteurs d'écran, mis à jour 800 ms après le dernier changement (le compte
	// visible, lui, suit chaque frappe, sans région `aria-live`).
	let annonce = $state('');
	let premiereAnnonce = true;
	$effect(() => {
		const texte = `${visibles.length} tiers affiché(s) sur ${vue.tiers.length} chargé(s).`;
		if (premiereAnnonce) {
			premiereAnnonce = false;
			return;
		}
		const minuteur = setTimeout(() => (annonce = texte), 800);
		return () => clearTimeout(minuteur);
	});
	const filtreActif = $derived(
		filtre.recherche.trim() !== '' || filtre.statut !== 'actifs' || filtre.type !== ''
	);
</script>

<form
	class="grille-filtre"
	role="search"
	aria-label="Rechercher dans les tiers"
	onsubmit={(e) => e.preventDefault()}
>
	<div class="champ">
		<label for="tiers-recherche">Code ou nom</label>
		<input id="tiers-recherche" type="search" autocomplete="off" bind:value={filtre.recherche} />
	</div>
	<div class="champ">
		<label for="tiers-statut">Statut</label>
		<select id="tiers-statut" bind:value={filtre.statut}>
			<option value="actifs">Actifs</option>
			<option value="archives">Archivés</option>
			<option value="tous">Tous</option>
		</select>
	</div>
	<div class="champ">
		<label for="tiers-type">Type</label>
		<select id="tiers-type" bind:value={filtre.type}>
			<option value="">Tous les types</option>
			{#each TYPES_TIERS as t (t)}
				<option value={t}>{libelleTypeTiers(t)}</option>
			{/each}
		</select>
	</div>
</form>

<!-- Annonce différée : une phrase par pause de frappe, jamais une par touche. -->
<p class="sr-only" role="status">{annonce}</p>
<p class="aide">
	{visibles.length} tiers affiché(s) sur {vue.tiers.length} chargé(s){vue.suite !== null
		? ' ; d’autres restent à charger'
		: ''}. L’API ne cherche pas côté serveur : la recherche et les filtres portent sur les tiers
	chargés.
</p>

{#if vue.erreur}
	<div class="message message-erreur" role="alert">
		<p>La suite de la liste n’a pas pu être chargée. {messageTiers(vue.erreur, 'liste')}</p>
	</div>
{/if}

{#if vue.tiers.length === 0 && vue.suite === null}
	<p>Ce dossier n’a encore aucun tiers.</p>
	{#if peutCreer}
		<p>
			<a class="bouton" href={resolve(`tiers/fiche/?cabinet=${cabinet}&dossier=${dossier}`)}>
				Créer le premier tiers
			</a>
		</p>
	{/if}
{:else}
	{#if visibles.length === 0}
		<p>
			Aucun tiers chargé ne correspond{filtreActif ? ' à ces critères' : ''}.
			{#if vue.suite !== null}Chargez la suite de la liste : d’autres tiers peuvent correspondre.{/if}
		</p>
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
					{#each visibles as t (t.id)}
						<tr>
							<th scope="row" class="mono">
								<a
									href={resolve(`tiers/fiche/?cabinet=${cabinet}&dossier=${dossier}&tiers=${t.id}`)}
								>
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
	{/if}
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
